//! Reporting periods in headers and sentences.

const MONTHS: &str =
    "january february march april may june july august september october november december";

/// Whether a figure is a first estimate or a later revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Basis {
    /// Marked `p`, or called preliminary.
    Preliminary,
    /// Marked `r`, or called revised.
    Revised,
}

/// One printed part of a period.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Element {
    Year(u16),
    Quarter(u8),
    Month(u8),
}

/// The period parts that a text names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Mentions {
    pub(crate) elements: Vec<Element>,
    pub(crate) basis: Option<Basis>,
    conflicting_basis: bool,
    range: Option<(Element, Element)>,
}

/// Whether the words name a period and nothing else, as in `November 2026`.
pub(crate) fn is_only_a_period(words: &[String]) -> bool {
    const OTHER_WORDS: &str =
        "first second third fourth quarter half year month months to date ytd";
    words.iter().all(|word| {
        crate::words::in_list(OTHER_WORDS, word) || !Mentions::find(word).elements.is_empty()
    })
}

/// Whether the text between two words makes them the ends of a range.
fn joins_a_range(between: &str) -> bool {
    let join = between.trim();
    matches!(join, "-" | "–" | "—")
        || ["to", "through", "thru"]
            .iter()
            .any(|word| join.eq_ignore_ascii_case(word))
}

impl Mentions {
    pub(crate) fn find(text: &str) -> Self {
        let mut found = Self::default();
        let mut last: Option<(Element, usize)> = None;
        let raw: Vec<&str> = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect();
        for (index, word) in raw.iter().enumerate() {
            let next = raw.get(index + 1).copied().unwrap_or_default();
            let element = if let Some((year, basis)) = parse_year(word) {
                if let Some(basis) = basis {
                    found.conflicting_basis |=
                        found.basis.replace(basis).is_some_and(|old| old != basis);
                }
                Element::Year(year)
            } else if let Some(month) = parse_month(word, next) {
                Element::Month(month)
            } else if let Some(quarter) = parse_quarter(word, next) {
                Element::Quarter(quarter)
            } else {
                continue;
            };
            let start = word.as_ptr().addr() - text.as_ptr().addr();
            if let Some((before, end)) = last {
                let is_same_kind =
                    std::mem::discriminant(&before) == std::mem::discriminant(&element);
                if is_same_kind
                    && before != element
                    && text.get(end..start).is_some_and(joins_a_range)
                {
                    found.range = Some((before, element));
                }
            }
            last = Some((element, start + word.len()));
            found.insert_element(element);
        }
        found
    }

    fn insert_element(&mut self, element: Element) {
        if let Err(pos) = self.elements.binary_search(&element) {
            self.elements.insert(pos, element);
        }
    }

    pub(crate) fn include(&mut self, other: &Self) {
        for &el in &other.elements {
            self.insert_element(el);
        }
        self.conflicting_basis |=
            other.conflicting_basis || self.basis.zip(other.basis).is_some_and(|(a, b)| a != b);
        self.basis = self.basis.or(other.basis);
        self.range = self.range.or(other.range);
    }

    pub(crate) fn conflicts(&self) -> bool {
        if self.conflicting_basis {
            return true;
        }
        for (first, second) in self.elements.iter().zip(self.elements.iter().skip(1)) {
            if std::mem::discriminant(first) == std::mem::discriminant(second)
                && self.range != Some((*first, *second))
            {
                return true;
            }
        }
        for element in &self.elements {
            if let Element::Month(month) = element {
                let quarter = (month - 1) / 3 + 1;
                if self
                    .elements
                    .iter()
                    .any(|e| matches!(e, Element::Quarter(q) if *q != quarter))
                {
                    return true;
                }
            }
        }
        false
    }

    pub(crate) fn year(&self) -> Option<u16> {
        self.only(|element| match element {
            Element::Year(year) => Some(year),
            _ => None,
        })
    }

    /// The first and the last year.
    pub(crate) fn years(&self) -> Option<(u16, u16)> {
        let mut years = self.elements.iter().filter_map(|element| match element {
            Element::Year(year) => Some(*year),
            _ => None,
        });
        let first = years.next()?;
        Some((first, years.next_back().unwrap_or(first)))
    }

    pub(crate) fn quarter(&self) -> Option<u8> {
        self.only(|element| match element {
            Element::Quarter(quarter) => Some(quarter),
            _ => None,
        })
    }

    pub(crate) fn month(&self) -> Option<u8> {
        self.only(|element| match element {
            Element::Month(month) => Some(month),
            _ => None,
        })
    }

    fn only<T>(&self, pick: impl Fn(Element) -> Option<T>) -> Option<T> {
        let mut picked = self.elements.iter().filter_map(|element| pick(*element));
        let first = picked.next()?;
        picked.next().is_none().then_some(first)
    }
}

fn parse_year(word: &str) -> Option<(u16, Option<Basis>)> {
    let word = word
        .get(..2)
        .filter(|prefix| prefix.eq_ignore_ascii_case("fy"))
        .and_then(|_| word.get(2..))
        .unwrap_or(word);
    let digits = word.get(..4)?;
    let basis = match word.get(4..)? {
        "" => None,
        "p" | "P" => Some(Basis::Preliminary),
        "r" | "R" => Some(Basis::Revised),
        _ => return None,
    };
    let year = digits.parse().ok()?;
    (1800..=2200).contains(&year).then_some((year, basis))
}

fn parse_month(word: &str, next: &str) -> Option<u8> {
    let is_modal_verb = word == "may" || (word == "May" && parse_year(next).is_none());
    if is_modal_verb && !next.is_empty() {
        return None;
    }
    let lower = word.to_lowercase();
    let position = MONTHS.split(' ').position(|month| {
        month == lower
            || lower.len() == 3 && month.starts_with(&lower)
            || lower == "sept" && month == "september"
    })?;
    u8::try_from(position + 1).ok()
}

fn parse_quarter(word: &str, next: &str) -> Option<u8> {
    let lower = word.to_lowercase();
    match lower.as_str() {
        "q1" => return Some(1),
        "q2" => return Some(2),
        "q3" => return Some(3),
        "q4" => return Some(4),
        _ => {}
    }
    if !next.eq_ignore_ascii_case("quarter") {
        return None;
    }
    match lower.as_str() {
        "first" | "1st" => Some(1),
        "second" | "2nd" => Some(2),
        "third" | "3rd" => Some(3),
        "fourth" | "4th" => Some(4),
        _ => None,
    }
}
