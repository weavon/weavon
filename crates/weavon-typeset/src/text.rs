//! Builders of short strings without `core::fmt`, which keep the program small.

use weavon_data::push_u64;

/// A PDF reader can limit an integer to 2147483647 (ISO 32000-1, Annex C).
const MAX_NUMBER: f64 = 1e9;

/// Appends a number with at most two decimals and no trailing zeros. A value
/// that is not finite gives `0`. The largest absolute value is 1000000000.
#[inline(never)]
pub fn push_num(out: &mut String, value: f64) {
    if !value.is_finite() {
        out.push('0');
        return;
    }
    let scaled = (value.clamp(-MAX_NUMBER, MAX_NUMBER) * 100.0).round();
    if scaled == 0.0 {
        out.push('0');
        return;
    }
    let neg = scaled < 0.0;
    let abs = scaled.abs() as u64;
    if neg {
        out.push('-');
    }
    let whole = abs / 100;
    let frac = abs % 100;
    push_u64(out, whole);
    if frac != 0 {
        out.push('.');
        if frac.is_multiple_of(10) {
            out.push((b'0' + (frac / 10) as u8) as char);
        } else {
            out.push((b'0' + (frac / 10) as u8) as char);
            out.push((b'0' + (frac % 10) as u8) as char);
        }
    }
}

/// Appends a slice of string parts without `core::fmt`.
#[inline(never)]
pub fn push_parts(out: &mut String, parts: &[&str]) {
    for part in parts {
        out.push_str(part);
    }
}

/// Collapses runs of whitespace into single ASCII spaces.
#[inline(never)]
pub(crate) fn collapse_ws(text: &str) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// Joins a directory path and a trailing path component with `/`.
#[inline(never)]
pub(crate) fn join_path(dir: &str, suffix: &str) -> String {
    cat3(
        dir.trim_end_matches('/'),
        "/",
        suffix.trim_start_matches('/'),
    )
}

/// Concatenates two slices into a `String`.
#[inline(never)]
pub(crate) fn cat2(a: &str, b: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len());
    out.push_str(a);
    out.push_str(b);
    out
}

/// Concatenates three slices into a `String`.
#[inline(never)]
pub(crate) fn cat3(a: &str, b: &str, c: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len() + c.len());
    out.push_str(a);
    out.push_str(b);
    out.push_str(c);
    out
}

/// Formats `{a}{n}{b}` without `core::fmt`.
#[inline(never)]
pub(crate) fn cat_u(a: &str, n: u64, b: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len() + 20);
    out.push_str(a);
    push_u64(&mut out, n);
    out.push_str(b);
    out
}

/// Formats `{a}{n}{b}{m}{c}` without `core::fmt`.
#[inline(never)]
pub(crate) fn cat_u2(a: &str, n: u64, b: &str, m: u64, c: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len() + c.len() + 40);
    out.push_str(a);
    push_u64(&mut out, n);
    out.push_str(b);
    push_u64(&mut out, m);
    out.push_str(c);
    out
}

/// Formats `{a}{n}{b}{s}{c}` without `core::fmt`.
#[inline(never)]
pub(crate) fn cat_us(a: &str, n: u64, b: &str, s: &str, c: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len() + s.len() + c.len() + 20);
    out.push_str(a);
    push_u64(&mut out, n);
    out.push_str(b);
    out.push_str(s);
    out.push_str(c);
    out
}
