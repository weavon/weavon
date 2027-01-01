use std::collections::HashSet;

use crate::cold_tables::{self, message};
use crate::text::{cat2, push_parts};

/// A part of a style sheet that the embedded PDF parser ignores.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CssWarning {
    /// A short summary of the ignored rule or declaration.
    pub summary: String,
}

/// Collects ignored style sheet parts once per selector or property.
#[derive(Default)]
pub(crate) struct Notes {
    capture: bool,
    seen: HashSet<String>,
    list: Vec<Option<CssWarning>>,
}

/// A reserved position for a warning whose condition is known later.
pub(crate) struct WarningSlot {
    index: usize,
    key: String,
}

impl Notes {
    pub(super) fn new() -> Self {
        Self {
            capture: true,
            ..Self::default()
        }
    }

    pub(super) fn silent() -> Self {
        Self::default()
    }

    pub(super) fn warnings(self) -> Vec<CssWarning> {
        self.list.into_iter().flatten().collect()
    }

    pub(super) fn capturing(&self) -> bool {
        self.capture
    }

    #[cold]
    #[inline(never)]
    fn push(&mut self, key: String, summary: String) {
        if self.capture && self.seen.insert(key) {
            self.list.push(Some(CssWarning { summary }));
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn rule(&mut self, selector: &str, body: &str) {
        if !self.capture {
            return;
        }
        let selector_key = selector.trim();
        let selector = clip(selector_key, 48);
        let first = super::truncate_utf8(body, 192)
            .split(';')
            .map(str::trim)
            .find(|part| !part.is_empty())
            .map(|part| clip(part, 48));
        let summary = match first {
            Some(first) => message(cold_tables::CSS_RULE_FIRST, &[&selector, &first]),
            None => message(cold_tables::CSS_RULE_ONLY, &[&selector]),
        };
        self.push(cat2("rule:", selector_key), summary);
    }

    #[cold]
    #[inline(never)]
    pub(super) fn property(&mut self, rule: &str, name: &str, value: &str) {
        if !self.capture {
            return;
        }
        let key = cat2("property:", name);
        let name = clip(name, 24);
        let value = clip(value, 32);
        let context = clip(rule, 32);
        self.push(
            key,
            message(cold_tables::CSS_PROPERTY, &[&name, &context, &name, &value]),
        );
    }

    #[cold]
    #[inline(never)]
    pub(super) fn value(&mut self, rule: &str, name: &str, value: &str) {
        if !self.capture {
            return;
        }
        let mut key = String::with_capacity(7 + name.len() + value.len());
        push_parts(&mut key, &["value:", name, ":", value]);
        let summary = value_summary(rule, name, value);
        self.push(key, summary);
    }

    /// Reserves the position of a value warning that is emitted only when a
    /// deferred `var()` declaration stays unresolved.
    pub(super) fn reserve_value(
        &mut self,
        rule: &str,
        name: &str,
        value: &str,
    ) -> Option<WarningSlot> {
        if !self.capture {
            return None;
        }
        let mut key = String::with_capacity(7 + name.len() + value.len());
        push_parts(&mut key, &["value:", name, ":", value]);
        if !self.seen.insert(key.clone()) {
            return None;
        }
        let index = self.list.len();
        self.list.push(None);
        let _ = rule;
        Some(WarningSlot { index, key })
    }

    /// Fills a reserved warning slot when its declaration did not resolve,
    /// or drops it when the declaration applied.
    pub(super) fn settle_value(
        &mut self,
        slot: WarningSlot,
        rule: &str,
        name: &str,
        value: &str,
        unresolved: bool,
    ) {
        if !unresolved {
            self.seen.remove(&slot.key);
            return;
        }
        let summary = value_summary(rule, name, value);
        if let Some(entry) = self.list.get_mut(slot.index) {
            *entry = Some(CssWarning { summary });
        }
    }

    pub(super) fn declaration_value<'a>(&mut self, value: &'a str) -> &'a str {
        let value = value.trim();
        if let Some((plain, priority)) = value.rsplit_once('!')
            && priority.trim_start().eq_ignore_ascii_case("important")
        {
            if self.capture {
                self.push(
                    "!important".into(),
                    cold_tables::text(cold_tables::CSS_IMPORTANT).to_owned(),
                );
            }
            return plain.trim_end();
        }
        value
    }

    #[cold]
    #[inline(never)]
    pub(super) fn limit(&mut self, what: &str) {
        if !self.capture {
            return;
        }
        let what = clip(what, 32);
        self.push(
            cat2("limit:", &what),
            message(cold_tables::CSS_LIMIT, &[&what]),
        );
    }
}

#[cold]
#[inline(never)]
fn value_summary(rule: &str, name: &str, value: &str) -> String {
    let name = clip(name, 24);
    let value = clip(value, 32);
    let context = clip(rule, 32);
    message(
        cold_tables::CSS_VALUE,
        &[&value, &name, &context, &name, &value],
    )
}

pub(super) fn has_var(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut i = 0;
    while let Some(&byte) = bytes.get(i) {
        if matches!(byte, b'\'' | b'"') {
            i = super::skip_string(bytes, i);
        } else if bytes
            .get(i..i + 4)
            .is_some_and(|token| token.eq_ignore_ascii_case(b"var("))
            && (i == 0
                || !(bytes[i - 1].is_ascii_alphanumeric() || matches!(bytes[i - 1], b'-' | b'_')))
        {
            return true;
        } else {
            i += 1;
        }
    }
    false
}

pub(super) fn set<T>(slot: &mut Option<T>, parsed: Option<T>) -> bool {
    if let Some(parsed) = parsed {
        *slot = Some(parsed);
        true
    } else {
        false
    }
}

fn clip(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut space = false;
    for ch in text.trim().chars() {
        if ch.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        let need = usize::from(space) + ch.len_utf8();
        if out.len() + need > max {
            break;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(ch);
    }
    out
}
