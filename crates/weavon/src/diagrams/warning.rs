//! Fallback warnings from the DOT and D2 parsers.
//!
//! A parser that meets a value it does not support keeps drawing with a
//! fallback and records a warning here, so the setting is not dropped
//! silently. Each setting and value is reported once per diagram.

use std::collections::HashSet;

use super::graph::Graph;

/// A setting that a parser could not honor and replaced with a fallback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Warning {
    /// The setting, for example `shape` or `edge style`.
    pub(crate) setting: &'static str,
    /// The value that the source wrote.
    pub(crate) value: String,
    /// What the drawing uses instead, for example `as a box`.
    pub(crate) fallback: &'static str,
}

/// The fallback warnings of one diagram in source order, without repeats.
#[derive(Debug, Default)]
pub(crate) struct Warnings {
    seen: HashSet<(&'static str, String)>,
    list: Vec<Warning>,
}

impl Warnings {
    /// Records an unsupported `value` of `setting` and the `fallback` that
    /// the drawing uses instead, once for each setting and value.
    pub(crate) fn unknown(&mut self, setting: &'static str, value: &str, fallback: &'static str) {
        if self.seen.insert((setting, value.to_owned())) {
            self.list.push(Warning {
                setting,
                value: value.to_owned(),
                fallback,
            });
        }
    }

    pub(crate) fn into_vec(self) -> Vec<Warning> {
        self.list
    }
}

/// The graph of a parsed diagram and the fallbacks that the parser took.
#[derive(Debug)]
pub(crate) struct Parsed {
    pub(crate) graph: Graph,
    pub(crate) warnings: Vec<Warning>,
}
