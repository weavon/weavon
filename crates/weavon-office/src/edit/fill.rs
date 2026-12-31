use std::collections::BTreeMap;
use std::ops::Range;

use super::types::{EditResult, FillMode, FillReport};
use crate::gather::Gather as _;

pub(super) struct Placeholder<'t> {
    pub(super) range: Range<usize>,
    pub(super) key: &'t str,
}

#[cold]
#[inline(never)]
pub(super) fn placeholders(text: &str) -> Vec<Placeholder<'_>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(open) = text.get(from..).and_then(|rest| rest.find("{{")) {
        let start = from + open;
        let inner_start = start + 2;
        let close = text
            .get(inner_start..)
            .and_then(|rest| rest.find("}}"))
            .map(|at| inner_start + at);
        let key = close.and_then(|close| text.get(inner_start..close));
        match (close, key) {
            (Some(close), Some(raw))
                if !raw.contains(['{', '}', '\n', '\r']) && !raw.trim().is_empty() =>
            {
                found.push(Placeholder {
                    range: start..close + 2,
                    key: raw.trim(),
                });
                from = close + 2;
            }
            _ => from = start + 1,
        }
    }
    found
}

#[cold]
#[inline(never)]
pub(super) fn substitute<'v>(
    text: &str,
    values: &dyn Fn(&str) -> Option<&'v str>,
    max_len: usize,
) -> Option<String> {
    let found: Vec<(Range<usize>, &str)> = placeholders(text)
        .into_iter()
        .filter_map(|placeholder| Some((placeholder.range, values(placeholder.key)?)))
        .gather();
    let removed: usize = found.iter().map(|(range, _)| range.len()).sum();
    let added = found
        .iter()
        .fold(0_usize, |sum, (_, value)| sum.saturating_add(value.len()));
    let len = (text.len() - removed).saturating_add(added);
    if len > max_len {
        return None;
    }
    let mut out = String::with_capacity(len);
    let mut kept = 0;
    for (range, value) in found {
        out.push_str(text.get(kept..range.start).unwrap_or_default());
        out.push_str(value);
        kept = range.end;
    }
    out.push_str(text.get(kept..).unwrap_or_default());
    Some(out)
}

pub(super) struct Tally<'v, V> {
    values: &'v BTreeMap<String, V>,
    report: FillReport,
}

impl<'v, V> Tally<'v, V> {
    pub(super) fn new(values: &'v BTreeMap<String, V>) -> Self {
        Tally {
            values,
            report: FillReport::default(),
        }
    }

    pub(super) fn take(&mut self, key: &str) -> Option<&'v V> {
        let value = self.values.get(key);
        if value.is_some() {
            *self.report.filled.entry(key.to_owned()).or_default() += 1;
        } else {
            self.report.missing.insert(key.to_owned());
        }
        value
    }

    #[cold]
    #[inline(never)]
    pub(super) fn finish(mut self, mode: FillMode) -> EditResult<FillReport> {
        if mode == FillMode::Strict && !self.report.missing.is_empty() {
            let keys: Vec<&str> = self.report.missing.iter().map(String::as_str).gather();
            return Err(edit_err!(
                UnfilledPlaceholder,
                "The placeholders {} have no value",
                keys.join(", ")
            ));
        }
        self.report.unused = self
            .values
            .keys()
            .filter(|key| !self.report.filled.contains_key(*key))
            .cloned()
            .collect();
        Ok(self.report)
    }
}

pub(super) fn marker_char<'t>(texts: impl Iterator<Item = &'t str> + Clone) -> EditResult<char> {
    ('\u{E000}'..='\u{F8FF}')
        .find(|&ch| texts.clone().all(|text| !text.contains(ch)))
        .ok_or_else(|| edit_err!(Unsupported, "The text holds each private-use character"))
}

pub(super) fn marker(ch: char, index: usize) -> String {
    let mut out = String::new();
    out.push(ch);
    out.push_str(&weavon_data::usize_str(index));
    out.push(ch);
    out
}
