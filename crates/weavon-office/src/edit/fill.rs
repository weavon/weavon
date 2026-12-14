use std::collections::BTreeMap;
use std::ops::Range;

use super::types::{EditError, EditErrorKind, EditResult, FillMode, FillReport, unsupported};

pub(super) struct Placeholder<'t> {
    pub(super) range: Range<usize>,
    pub(super) key: &'t str,
}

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

pub(super) fn substitute(text: &str, values: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut kept = 0;
    for placeholder in placeholders(text) {
        if let Some(value) = values(placeholder.key) {
            out.push_str(text.get(kept..placeholder.range.start).unwrap_or_default());
            out.push_str(&value);
            kept = placeholder.range.end;
        }
    }
    out.push_str(text.get(kept..).unwrap_or_default());
    out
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

    pub(super) fn finish(mut self, mode: FillMode) -> EditResult<FillReport> {
        if mode == FillMode::Strict && !self.report.missing.is_empty() {
            let keys: Vec<&str> = self.report.missing.iter().map(String::as_str).collect();
            return Err(EditError::new(
                EditErrorKind::UnfilledPlaceholder,
                format!("The placeholders {} have no value", keys.join(", ")),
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
        .ok_or_else(|| unsupported("The text holds each private-use character"))
}

pub(super) fn marker(ch: char, index: usize) -> String {
    format!("{ch}{index}{ch}")
}
