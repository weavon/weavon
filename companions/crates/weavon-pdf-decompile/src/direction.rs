//! Recover reading order from left-to-right paint positions.

use super::*;
use crate::unicode::right_to_left;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Direction {
    Left,
    Right,
    Neutral,
}
impl Direction {
    /// Numbers run from left to right inside every script.
    pub fn of(text: &str) -> Self {
        let mut found = Self::Neutral;
        for c in text.chars() {
            if right_to_left(c) {
                return Self::Right;
            }
            if c.is_alphanumeric() {
                found = Self::Left
            }
        }
        found
    }
}

/// Order items that were sorted by position. The larger side sets the base
/// direction. Runs of the other direction keep their own order.
pub(crate) fn logical(items: &[Direction]) -> Vec<usize> {
    let count = |d| items.iter().filter(|&&i| i == d).count();
    let (rights, lefts) = (count(Direction::Right), count(Direction::Left));
    let mut order = (0..items.len()).collect::<Vec<_>>();
    if rights == 0 {
        return order;
    }
    let base_right = rights >= lefts;
    if base_right {
        order.reverse();
    }
    let embedded = if base_right {
        Direction::Left
    } else {
        Direction::Right
    };
    let mut at = 0;
    while at < order.len() {
        if items[order[at]] != embedded {
            at += 1;
            continue;
        }
        let mut last = at;
        let mut end = at;
        while end < order.len() {
            match items[order[end]] {
                d if d == embedded => last = end,
                Direction::Neutral => {}
                _ => break,
            }
            end += 1;
        }
        order[at..=last].reverse();
        at = last + 1;
    }
    order
}
/// Brackets mirror and accents move when text is reversed, and embedded
/// numbers or Latin words depend on context. Only plain letters are certain.
pub(crate) fn certain(text: &str) -> bool {
    Direction::of(text) != Direction::Right
        || text.chars().all(|c| {
            c == ' '
                || ".,:!?-".contains(c)
                || right_to_left(c) && c.is_alphabetic() && !matches!(c, '\u{591}'..='\u{5bd}' | '\u{5bf}'..='\u{5c7}' | '\u{610}'..='\u{61a}' | '\u{64b}'..='\u{65f}' | '\u{670}' | '\u{6d6}'..='\u{6ed}' | '\u{fb1e}')
        })
}
