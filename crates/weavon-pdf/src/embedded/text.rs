//! Builders of short strings without `core::fmt`, which keep the program small.

use weavon_data::push_u64;

/// The largest absolute value that [`push_num`] writes. It is far above any
/// page coordinate and far below the integer limit of PDF readers.
const MAX_NUMBER: f64 = 1e9;

/// Appends a number with at most two decimals and no trailing zeros. A value
/// that is not finite gives `0`, and a very large value gives 1000000000, so
/// the output is always a valid decimal number.
#[inline(never)]
pub(super) fn push_num(out: &mut String, value: f64) {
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
pub(super) fn push_parts(out: &mut String, parts: &[&str]) {
    for part in parts {
        out.push_str(part);
    }
}

/// Concatenates string parts into a `String` without `core::fmt`.
#[inline(never)]
pub(super) fn concat_parts(parts: &[&str]) -> String {
    let cap: usize = parts.iter().map(|p| p.len()).sum();
    let mut out = String::with_capacity(cap);
    push_parts(&mut out, parts);
    out
}

/// Concatenates two slices into a `String`.
#[inline(never)]
pub(super) fn cat2(a: &str, b: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len());
    out.push_str(a);
    out.push_str(b);
    out
}

/// Concatenates three slices into a `String`.
#[inline(never)]
pub(super) fn cat3(a: &str, b: &str, c: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len() + c.len());
    out.push_str(a);
    out.push_str(b);
    out.push_str(c);
    out
}

/// Formats `{a}{n}{b}` without `core::fmt`.
#[inline(never)]
pub(super) fn cat_u(a: &str, n: u64, b: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len() + 20);
    out.push_str(a);
    push_u64(&mut out, n);
    out.push_str(b);
    out
}

/// Formats `{a}{n}{b}{m}{c}` without `core::fmt`.
#[inline(never)]
pub(super) fn cat_u2(a: &str, n: u64, b: &str, m: u64, c: &str) -> String {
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
pub(super) fn cat_us(a: &str, n: u64, b: &str, s: &str, c: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len() + s.len() + c.len() + 20);
    out.push_str(a);
    push_u64(&mut out, n);
    out.push_str(b);
    out.push_str(s);
    out.push_str(c);
    out
}
