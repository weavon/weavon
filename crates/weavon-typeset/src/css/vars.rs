//! CSS custom properties (`--name`) and the `var()` function.
//!
//! A custom property inherits from its parent and its value is substituted
//! into a declaration before the declaration's property parser runs. A missing
//! variable without a fallback, or a cycle of custom properties, makes the
//! declaration invalid, so it does not apply.

use super::notes::has_var;
use super::*;

/// The largest nesting of `var()` substitutions.
const MAX_VAR_DEPTH: usize = 16;

/// The resolved custom properties of one element: the name and its value, or
/// `None` when the value is invalid (a cycle or an unresolved `var()`).
pub(crate) type VarMap = Vec<(String, Option<String>)>;

/// Looks up the value of the custom property `name` in `env`.
pub(super) fn lookup<'a>(env: &'a [(String, Option<String>)], name: &str) -> Option<&'a str> {
    env.iter()
        .rev()
        .find(|(key, _)| key == name)
        .and_then(|(_, value)| value.as_deref())
}

/// Substitutes every `var()` in `value`. Returns `None` when a variable has
/// no value and no fallback.
pub(crate) fn resolve_value(value: &str, env: &[(String, Option<String>)]) -> Option<String> {
    substitute(value, &|name| lookup(env, name).map(str::to_owned))
}

fn substitute(value: &str, lookup: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    substitute_depth(value, lookup, 0)
}

fn substitute_depth(
    value: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
    depth: usize,
) -> Option<String> {
    if depth > MAX_VAR_DEPTH {
        return None;
    }
    if !has_var(value) {
        return Some(value.to_owned());
    }
    let bytes = value.as_bytes();
    let mut out = String::with_capacity(value.len());
    let mut i = 0usize;
    let mut kept = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' || b == b'\'' {
            i = skip_string(bytes, i);
            continue;
        }
        if is_var_start(bytes, i) {
            let open = i + 3;
            let (inner, end) = scan_parens(value, open)?;
            out.push_str(str_range(value, kept, i));
            let comma = find_top_level(inner.as_bytes(), 0, b',');
            let name = str_range(inner, 0, comma).trim();
            if !name.starts_with("--") || !is_css_ident(name) {
                return None;
            }
            let fallback = (comma < inner.len()).then(|| str_from(inner, comma + 1).trim());
            let resolved = match lookup(name) {
                Some(value) => value,
                None => substitute_depth(fallback?, lookup, depth + 1)?,
            };
            out.push_str(&resolved);
            i = end;
            kept = i;
            continue;
        }
        i += 1;
    }
    out.push_str(str_from(value, kept));
    Some(out)
}

fn is_var_start(bytes: &[u8], i: usize) -> bool {
    if i > 0
        && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'-' || bytes[i - 1] == b'_')
    {
        return false;
    }
    bytes
        .get(i..i + 4)
        .is_some_and(|head| head.eq_ignore_ascii_case(b"var("))
}

/// Resolves the custom properties that `own` declares on top of the inherited
/// properties `parent`.
pub(crate) fn resolve_custom_props(
    parent: &[(String, Option<String>)],
    own: &[(String, String)],
) -> VarMap {
    let mut env = parent.to_vec();
    if own.is_empty() {
        return env;
    }
    let mut raw: Vec<(String, String)> = Vec::new();
    for (name, value) in own {
        set_raw(&mut raw, name, value.clone());
    }
    for (name, _) in &raw {
        let value = resolve_one(name, &raw, parent, &[], 0);
        set_var(&mut env, name, value);
    }
    env
}

fn resolve_one(
    name: &str,
    raw: &[(String, String)],
    parent: &[(String, Option<String>)],
    visiting: &[String],
    depth: usize,
) -> Option<String> {
    if depth > MAX_VAR_DEPTH || visiting.iter().any(|seen| seen == name) {
        return None;
    }
    let value = raw
        .iter()
        .rev()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())?;
    let mut next = visiting.to_vec();
    next.push(name.to_owned());
    substitute(value, &|name| {
        if raw.iter().any(|(key, _)| key == name) {
            resolve_one(name, raw, parent, &next, depth + 1)
        } else {
            lookup(parent, name).map(str::to_owned)
        }
    })
}

fn set_raw(raw: &mut Vec<(String, String)>, name: &str, value: String) {
    if let Some(entry) = raw.iter_mut().find(|(key, _)| key == name) {
        entry.1 = value;
    } else {
        raw.push((name.to_owned(), value));
    }
}

/// Sets `name` in `env`, replacing an earlier entry of the same name.
pub(super) fn set_var(env: &mut VarMap, name: &str, value: Option<String>) {
    if let Some(entry) = env.iter_mut().find(|(key, _)| key == name) {
        entry.1 = value;
    } else {
        env.push((name.to_owned(), value));
    }
}
