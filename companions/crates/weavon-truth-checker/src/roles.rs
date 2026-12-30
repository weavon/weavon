//! What the label of a row says about its place in a sum.

use crate::classify::is_non_additive_label;
use crate::table::{Grid, Row};
use crate::words::{has_any, has_phrase};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TotalKind {
    /// `Total`, `Subtotal`, `Grand total`, `All items` or `Combined`.
    Named,
    /// A named total that leaves something out, as in `Total, excluding food`.
    Qualified,
    /// `Net income`, which adds and subtracts.
    Net,
    /// A row with a line above its numbers.
    Ruled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// An empty line.
    Break,
    /// A label with no numbers.
    Heading,
    /// A rate, an average or an `of which` row.
    Excluded,
    Item,
    Total(TotalKind),
}

pub(crate) fn role_of(
    row: &Row,
    words: &[String],
    has_values: bool,
    is_non_additive: bool,
) -> Role {
    if !has_values {
        return if words.is_empty() {
            Role::Break
        } else {
            Role::Heading
        };
    }
    let is_part_note = has_phrase(words, &["of which"])
        || words.first().is_some_and(|word| {
            ["including", "memo", "memorandum", "addendum"].contains(&word.as_str())
        });
    if is_non_additive || is_non_additive_label(words) || is_part_note {
        return Role::Excluded;
    }
    match total_kind(words) {
        Some(kind) => Role::Total(kind),
        None if row.rule_above => Role::Total(TotalKind::Ruled),
        None => Role::Item,
    }
}

pub(crate) fn total_kind(words: &[String]) -> Option<TotalKind> {
    const TOTAL_WORDS: &[&str] = &["total", "totals", "subtotal", "subtotals", "combined"];
    const LEAVES_OUT: &[&str] = &[
        "excluding",
        "excl",
        "except",
        "ex",
        "less",
        "before",
        "after",
        "without",
    ];
    let is_total_word =
        |word: Option<&String>| word.is_some_and(|word| TOTAL_WORDS.contains(&word.as_str()));
    let starts = |phrase: &[&str]| {
        words.len() >= phrase.len() && words.iter().zip(phrase).all(|(a, b)| a == b)
    };
    let before_last = words
        .len()
        .checked_sub(2)
        .and_then(|index| words.get(index));
    let is_named = is_total_word(words.first())
        || starts(&["grand", "total"])
        || starts(&["sub", "total"])
        || starts(&["all", "items"])
        || is_total_word(words.last()) && before_last.is_none_or(|word| word != "of");
    if is_named {
        let leaves_out = has_any(words, LEAVES_OUT) || has_phrase(words, &["other than", "net of"]);
        return Some(if leaves_out {
            TotalKind::Qualified
        } else {
            TotalKind::Named
        });
    }
    starts(&["net"]).then_some(TotalKind::Net)
}

/// Whether the label subtracts its number.
pub(crate) fn is_contra(words: &[String]) -> bool {
    const CONTRA_WORDS: &[&str] = &[
        "less",
        "minus",
        "deduct",
        "deductions",
        "expense",
        "expenses",
        "cost",
        "costs",
        "imports",
        "tax",
        "taxes",
        "loss",
        "losses",
        "discounts",
        "returns",
        "refunds",
        "depreciation",
        "amortization",
        "outflows",
        "payments",
        "withdrawals",
        "liabilities",
    ];
    has_any(words, CONTRA_WORDS)
}

/// Whether the notes or the caption say that some addends are not printed.
pub(crate) fn is_partial(grid: &Grid<'_>, target: usize) -> bool {
    const PARTIAL_PHRASES: &[&str] = &[
        "not shown",
        "not listed",
        "not separately",
        "do not add",
        "does not add",
        "do not sum",
        "does not sum",
        "not additive",
        "withheld",
        "suppressed",
        "not included",
    ];
    const PART_WORDS: &[&str] = &["selected", "major", "main", "principal", "leading", "top"];
    let is_part_label = grid
        .rows
        .get(target)
        .is_some_and(|row| has_any(&row.label.words, PART_WORDS));
    is_part_label
        || has_any(&crate::words::words(&grid.table.title), &["selected"])
        || grid
            .notes_of(target)
            .any(|note| has_phrase(&note.words(), PARTIAL_PHRASES))
}

/// Which side of its parts the named totals of a table are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Above,
    Below,
    Either,
}

pub(crate) fn side_of(roles: &[Role]) -> Side {
    let mut valued = roles
        .iter()
        .filter(|role| matches!(role, Role::Item | Role::Total(_)));
    let is_named = |role: Option<&Role>| role == Some(&Role::Total(TotalKind::Named));
    let first = is_named(valued.next());
    let last = is_named(valued.next_back());
    match (first, last) {
        (true, false) => Side::Above,
        (false, true) => Side::Below,
        _ => Side::Either,
    }
}
