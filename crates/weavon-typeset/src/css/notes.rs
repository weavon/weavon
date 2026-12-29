use std::collections::HashSet;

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
    list: Vec<CssWarning>,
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
        self.list
    }

    pub(super) fn capturing(&self) -> bool {
        self.capture
    }

    fn push(&mut self, key: String, summary: String) {
        if self.capture && self.seen.insert(key) {
            self.list.push(CssWarning { summary });
        }
    }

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
            Some(first) => format!("the rule '{selector} {{ {first} }}'"),
            None => format!("the rule '{selector}'"),
        };
        self.push(format!("rule:{selector_key}"), summary);
    }

    pub(super) fn property(&mut self, rule: &str, name: &str, value: &str) {
        if !self.capture {
            return;
        }
        let key = format!("property:{name}");
        let name = clip(name, 24);
        let value = clip(value, 32);
        let context = clip(rule, 32);
        self.push(
            key,
            format!("the property '{name}' in '{context} {{ {name}: {value} }}'"),
        );
    }

    pub(super) fn value(&mut self, rule: &str, name: &str, value: &str) {
        if !self.capture {
            return;
        }
        let key = format!("value:{name}:{value}");
        let name = clip(name, 24);
        let value = clip(value, 32);
        let context = clip(rule, 32);
        self.push(
            key,
            format!("the value '{value}' of '{name}' in '{context} {{ {name}: {value} }}'"),
        );
    }

    pub(super) fn declaration_value<'a>(&mut self, value: &'a str) -> &'a str {
        let value = value.trim();
        if let Some((plain, priority)) = value.rsplit_once('!')
            && priority.trim_start().eq_ignore_ascii_case("important")
        {
            if self.capture {
                self.push("!important".into(), "the !important priority".into());
            }
            return plain.trim_end();
        }
        value
    }

    pub(super) fn limit(&mut self, what: &str) {
        if !self.capture {
            return;
        }
        let what = clip(what, 32);
        self.push(
            format!("limit:{what}"),
            format!("the CSS after the {what} limit"),
        );
    }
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

pub(super) fn assign<T>(
    notes: &mut Notes,
    rule: &str,
    name: &str,
    value: &str,
    slot: &mut Option<T>,
    parsed: Option<T>,
) {
    match parsed {
        Some(parsed) => *slot = Some(parsed),
        None => notes.value(rule, name, value),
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
