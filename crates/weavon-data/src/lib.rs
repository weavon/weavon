//! Templates, document labels and citation data that Weavon embeds.
//!
//! The Pandoc data templates use the BSD-3-Clause option. The dzslides
//! template uses the WTFPL. Weavon prepared the document labels and CSL data.
//! The core fonts (Croscore Arimo and Cousine subsets) use the Apache-2.0
//! licence, and the sRGB profile uses the MIT licence (see `fonts`).
//!
//! The build compresses the data files in groups. The crate decompresses
//! each group when a caller first asks for a file in that group.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod blob;
mod lzma;
mod message;
#[doc(hidden)]
pub use lzma::{lzma_decompress_prefix, lzma_has_run, lzma_str_once};
#[doc(hidden)]
pub use message::{
    MessageId, MessageTable, fill_template, format_template, message_id, nth_message, text_id,
};
pub mod cold;
pub mod csl;
pub mod fonts;
pub mod terms;

pub use blob::{inflate_text, inflate_zlib};
pub use csl::{default_style, locale_tags, locale_xml, page_labels};

/// Returns the content of the embedded data file `name`.
///
/// `name` is the path under `data/`, for example `templates/common.latex`.
/// The result is `None` when no such file exists.
pub fn data_file(name: &str) -> Option<&'static [u8]> {
    file(name).map(str::as_bytes)
}

fn file(name: &str) -> Option<&'static str> {
    let template = name.strip_prefix("templates/default.");
    let slot = blob::FILES.split('\n').position(|file| {
        match file.strip_prefix(blob::DEFAULT_TEMPLATE_MARK) {
            Some(format) => template == Some(format),
            None => file == name,
        }
    })?;
    Some(blob::text(slot))
}

const TEMPLATE_ALIASES: &str = concat!(
    "asciidoc_legacy asciidoc\n",
    "asciidoctor asciidoc\n",
    "bbcode_fluxbb bbcode\n",
    "bbcode_hubzilla bbcode\n",
    "bbcode_phpbb bbcode\n",
    "bbcode_steam bbcode\n",
    "bbcode_xenforo bbcode\n",
    "commonmark_x commonmark\n",
    "docbook docbook5\n",
    "docx openxml\n",
    "epub epub3\n",
    "fodt opendocument\n",
    "gfm commonmark\n",
    "html html5\n",
    "jats jats_archiving\n",
    "markdown_github markdown\n",
    "markdown_mmd markdown\n",
    "markdown_phpextra markdown\n",
    "markdown_strict markdown\n",
    "odt opendocument\n",
);

/// Returns the default template for the output format `format`, as
/// `pandoc -D FORMAT` prints it.
///
/// The format name must be exact. <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> does not accept a format with
/// extensions (for example `markdown+smart`), so this function does not
/// accept it either. The result is `None` when the format has no default
/// template (for example `json`) or is not known.
pub fn default_template(format: &str) -> Option<&'static str> {
    if format == "openxml" {
        // Only DOCX uses this template. OpenXML is not a writer name.
        return None;
    }
    let name = TEMPLATE_ALIASES
        .lines()
        .filter_map(|row| row.split_once(' '))
        .find_map(|(alias, name)| (alias == format).then_some(name))
        .unwrap_or(format);
    file(&concat2("templates/default.", name))
}

/// Concatenates two string slices without invoking `core::fmt`.
#[inline(never)]
pub fn concat2(a: &str, b: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len());
    out.push_str(a);
    out.push_str(b);
    out
}

/// Concatenates three string slices without invoking `core::fmt`.
#[inline(never)]
pub fn concat3(a: &str, b: &str, c: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len() + c.len());
    out.push_str(a);
    out.push_str(b);
    out.push_str(c);
    out
}

/// Concatenates four string slices without invoking `core::fmt`.
#[inline(never)]
pub fn concat4(a: &str, b: &str, c: &str, d: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len() + c.len() + d.len());
    out.push_str(a);
    out.push_str(b);
    out.push_str(c);
    out.push_str(d);
    out
}

/// Concatenates five string slices without invoking `core::fmt`.
#[inline(never)]
pub fn concat5(a: &str, b: &str, c: &str, d: &str, e: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len() + c.len() + d.len() + e.len());
    out.push_str(a);
    out.push_str(b);
    out.push_str(c);
    out.push_str(d);
    out.push_str(e);
    out
}

/// Concatenates a slice of string slices without invoking `core::fmt`.
#[inline(never)]
pub fn concat_slices(parts: &[&str]) -> String {
    let mut cap = 0usize;
    for part in parts {
        cap += part.len();
    }
    let mut out = String::with_capacity(cap);
    for part in parts {
        out.push_str(part);
    }
    out
}

/// Appends every slice in `parts` to `out` without invoking `core::fmt`.
#[inline(never)]
pub fn push_slices(out: &mut String, parts: &[&str]) {
    for part in parts {
        out.push_str(part);
    }
}

/// Appends the decimal representation of `n` to `out` without invoking `core::fmt`.
#[inline(never)]
pub fn push_u64(out: &mut String, mut n: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    if let Ok(s) = std::str::from_utf8(&buf[i..]) {
        out.push_str(s);
    }
}

/// Appends the decimal representation of `n` to `out` without invoking `core::fmt`.
#[inline(never)]
pub fn push_i64(out: &mut String, n: i64) {
    if n < 0 {
        out.push('-');
    }
    push_u64(out, n.unsigned_abs());
}

/// Appends the decimal representation of `n` to `out` without invoking `core::fmt`.
#[inline(never)]
pub fn push_usize(out: &mut String, n: usize) {
    push_u64(out, n as u64);
}

/// Formats `n` as a decimal `String` without invoking `core::fmt`.
#[inline(never)]
pub fn u64_str(n: u64) -> String {
    let mut out = String::new();
    push_u64(&mut out, n);
    out
}

/// Formats `n` as a decimal `String` without invoking `core::fmt`.
#[inline(never)]
pub fn i64_str(n: i64) -> String {
    let mut out = String::new();
    push_i64(&mut out, n);
    out
}

/// Formats `n` as a decimal `String` without invoking `core::fmt`.
#[inline(never)]
pub fn usize_str(n: usize) -> String {
    u64_str(n as u64)
}

/// Appends `n` in decimal, zero-padded on the left to at least `width` digits.
#[inline(never)]
pub fn push_u64_padded(out: &mut String, n: u64, width: usize) {
    let mut buf = [b'0'; 20];
    let mut i = buf.len();
    let mut v = n;
    loop {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    let digits = buf.len() - i;
    for _ in digits..width {
        out.push('0');
    }
    if let Ok(s) = std::str::from_utf8(&buf[i..]) {
        out.push_str(s);
    }
}

/// Appends `n` in hexadecimal, zero-padded on the left to at least `width` digits.
#[inline(never)]
pub fn push_hex(out: &mut String, mut n: u64, width: usize, upper: bool) {
    let digits_lut = if upper {
        b"0123456789ABCDEF"
    } else {
        b"0123456789abcdef"
    };
    let mut buf = [b'0'; 16];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = digits_lut[(n & 0xF) as usize];
        n >>= 4;
        if n == 0 {
            break;
        }
    }
    let digits = buf.len() - i;
    for _ in digits..width {
        out.push('0');
    }
    if let Ok(s) = std::str::from_utf8(&buf[i..]) {
        out.push_str(s);
    }
}

/// Concatenates `prefix` and the decimal representation of `n` without `core::fmt`.
#[inline(never)]
pub fn prefix_u64(prefix: &str, n: u64) -> String {
    let mut out = String::with_capacity(prefix.len() + 4);
    out.push_str(prefix);
    push_u64(&mut out, n);
    out
}

/// Concatenates `prefix`, the decimal representation of `n`, and `suffix` without `core::fmt`.
#[inline(never)]
pub fn wrap_u64(prefix: &str, n: u64, suffix: &str) -> String {
    let mut out = String::with_capacity(prefix.len() + suffix.len() + 4);
    out.push_str(prefix);
    push_u64(&mut out, n);
    out.push_str(suffix);
    out
}

/// Concatenates `prefix` and the decimal representation of `n` without `core::fmt`.
#[inline(never)]
pub fn prefix_i64(prefix: &str, n: i64) -> String {
    let mut out = String::with_capacity(prefix.len() + 4);
    out.push_str(prefix);
    push_i64(&mut out, n);
    out
}

/// Concatenates `prefix`, the decimal representation of `n`, and `suffix` without `core::fmt`.
#[inline(never)]
pub fn wrap_i64(prefix: &str, n: i64, suffix: &str) -> String {
    let mut out = String::with_capacity(prefix.len() + suffix.len() + 4);
    out.push_str(prefix);
    push_i64(&mut out, n);
    out.push_str(suffix);
    out
}

/// Appends `prefix` and the decimal representation of `n` to `out`.
#[inline(never)]
pub fn push_prefix_u64(out: &mut String, prefix: &str, n: u64) {
    out.push_str(prefix);
    push_u64(out, n);
}

/// Appends `prefix`, the decimal representation of `n`, and `suffix` to `out`.
#[inline(never)]
pub fn push_wrap_u64(out: &mut String, prefix: &str, n: u64, suffix: &str) {
    out.push_str(prefix);
    push_u64(out, n);
    out.push_str(suffix);
}

/// Appends `prefix` and the decimal representation of `n` to `out`.
#[inline(never)]
pub fn push_prefix_i64(out: &mut String, prefix: &str, n: i64) {
    out.push_str(prefix);
    push_i64(out, n);
}

/// Appends `prefix` and the decimal representation of `n`, and `suffix` to `out`.
#[inline(never)]
pub fn push_wrap_i64(out: &mut String, prefix: &str, n: i64, suffix: &str) {
    out.push_str(prefix);
    push_i64(out, n);
    out.push_str(suffix);
}

/// Appends `n` in decimal, zero-padded to at least `width` chars (including `-` for negatives,
/// matching Rust `{n:0width}`).
#[inline(never)]
pub fn push_i64_padded(out: &mut String, n: i64, width: usize) {
    if n < 0 {
        out.push('-');
        push_u64_padded(out, n.unsigned_abs(), width.saturating_sub(1));
    } else {
        push_u64_padded(out, n as u64, width);
    }
}

/// Concatenates `prefix` and `n` zero-padded to `width` chars (matching `format!("{prefix}{n:0width}")`).
#[inline(never)]
pub fn prefix_i64_padded(prefix: &str, n: i64, width: usize) -> String {
    let mut out = String::with_capacity(prefix.len() + width);
    out.push_str(prefix);
    push_i64_padded(&mut out, n, width);
    out
}

/// Appends two slices to `out` without building a stack slice array.
#[inline(never)]
pub fn push2(out: &mut String, a: &str, b: &str) {
    out.push_str(a);
    out.push_str(b);
}

/// Appends three slices to `out` without building a stack slice array.
#[inline(never)]
pub fn push3(out: &mut String, a: &str, b: &str, c: &str) {
    out.push_str(a);
    out.push_str(b);
    out.push_str(c);
}

/// Parses an ASCII base-10 `u64` without per-crate generic monomorphization.
#[inline(never)]
pub fn parse_u64(s: &str) -> Option<u64> {
    let bytes = s.as_bytes();
    let bytes = bytes.strip_prefix(b"+").unwrap_or(bytes);
    if bytes.is_empty() {
        return None;
    }
    let mut acc = 0u64;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        acc = acc.checked_mul(10)?.checked_add(u64::from(b - b'0'))?;
    }
    Some(acc)
}

/// Parses an ASCII base-10 `i64` without per-crate generic monomorphization.
#[inline(never)]
pub fn parse_i64(s: &str) -> Option<i64> {
    if let Some(rest) = s.strip_prefix('-') {
        if rest.starts_with('+') {
            return None;
        }
        let mag = parse_u64(rest)?;
        if mag == (i64::MAX as u64) + 1 {
            Some(i64::MIN)
        } else {
            i64::try_from(mag).ok().map(|v| -v)
        }
    } else {
        i64::try_from(parse_u64(s)?).ok()
    }
}

/// Parses an ASCII base-10 `usize` without per-crate generic monomorphization.
#[inline(never)]
pub fn parse_usize(s: &str) -> Option<usize> {
    usize::try_from(parse_u64(s)?).ok()
}

/// Parses an ASCII base-10 `u32` without per-crate generic monomorphization.
#[inline(never)]
pub fn parse_u32(s: &str) -> Option<u32> {
    u32::try_from(parse_u64(s)?).ok()
}

/// Parses an ASCII base-10 `i32` without per-crate generic monomorphization.
#[inline(never)]
pub fn parse_i32(s: &str) -> Option<i32> {
    i32::try_from(parse_i64(s)?).ok()
}

/// Parses an ASCII `f64` without per-crate generic monomorphization.
#[inline(never)]
pub fn parse_f64(s: &str) -> Option<f64> {
    s.parse().ok()
}

/// Formats `YYYY-MM-DD` without invoking `core::fmt`.
#[inline(never)]
pub fn iso_date(year: i64, month: u8, day: u8) -> String {
    let mut out = String::with_capacity(10);
    push_i64_padded(&mut out, year, 4);
    out.push('-');
    push_u64_padded(&mut out, u64::from(month), 2);
    out.push('-');
    push_u64_padded(&mut out, u64::from(day), 2);
    out
}

/// Formats `HH:MM:SS` (or `HH:MM` when `with_seconds` is false) from seconds-of-day without `core::fmt`.
#[inline(never)]
pub fn iso_hms(seconds: u64, with_seconds: bool) -> String {
    let mut out = String::with_capacity(8);
    push_u64_padded(&mut out, seconds / 3600, 2);
    out.push(':');
    push_u64_padded(&mut out, seconds / 60 % 60, 2);
    if with_seconds {
        out.push(':');
        push_u64_padded(&mut out, seconds % 60, 2);
    }
    out
}

/// Formats `YYYY-MM-DDTHH:MM:SSZ` without invoking `core::fmt`.
#[inline(never)]
pub fn iso_datetime(year: i64, month: u8, day: u8, seconds: u64) -> String {
    let mut out = iso_date(year, month, day);
    out.push('T');
    push_u64_padded(&mut out, seconds / 3600, 2);
    out.push(':');
    push_u64_padded(&mut out, seconds / 60 % 60, 2);
    out.push(':');
    push_u64_padded(&mut out, seconds % 60, 2);
    out.push('Z');
    out
}

/// Appends `s` formatted like Rust `{s:?}` via one shared `core::fmt` call.
#[inline(never)]
pub fn push_debug_str(out: &mut String, s: &str) {
    let _ = std::fmt::Write::write_fmt(out, format_args!("{s:?}"));
}

/// Formats `{s:?}{suffix}` without invoking `core::fmt`.
#[inline(never)]
pub fn debug_str_suffix(s: &str, suffix: &str) -> String {
    let mut out = String::with_capacity(s.len() + suffix.len() + 2);
    push_debug_str(&mut out, s);
    out.push_str(suffix);
    out
}

/// Formats `{prefix}{s:?}` without invoking `core::fmt`.
#[inline(never)]
pub fn prefix_debug_str(prefix: &str, s: &str) -> String {
    wrap_debug_str(prefix, s, "")
}

/// Formats `{prefix}{s:?}{suffix}` without invoking `core::fmt`.
#[inline(never)]
pub fn wrap_debug_str(prefix: &str, s: &str, suffix: &str) -> String {
    let mut out = String::with_capacity(prefix.len() + s.len() + suffix.len() + 2);
    out.push_str(prefix);
    push_debug_str(&mut out, s);
    out.push_str(suffix);
    out
}

/// Appends 6-digit hex `RRGGBB` to `out` without invoking `core::fmt`.
#[inline(never)]
pub fn push_rgb_hex(out: &mut String, r: u8, g: u8, b: u8, upper: bool) {
    let v = (u64::from(r) << 16) | (u64::from(g) << 8) | u64::from(b);
    push_hex(out, v, 6, upper);
}

/// Formats 6-digit hex `RRGGBB` wrapped with `prefix` and `suffix`.
#[inline(never)]
pub fn wrap_rgb_hex(prefix: &str, r: u8, g: u8, b: u8, suffix: &str, upper: bool) -> String {
    let mut out = String::with_capacity(prefix.len() + 6 + suffix.len());
    out.push_str(prefix);
    push_rgb_hex(&mut out, r, g, b, upper);
    out.push_str(suffix);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_TEMPLATE: &[&str] = &[
        "csljson", "fb2", "ipynb", "json", "native", "pdf", "pptx", "xml",
    ];

    #[test]
    fn each_format_gives_its_template_file() {
        for (format, path) in [
            ("asciidoctor", "templates/default.asciidoc"),
            ("bbcode_steam", "templates/default.bbcode"),
            ("docbook", "templates/default.docbook5"),
            ("docx", "templates/default.openxml"),
            ("epub", "templates/default.epub3"),
            ("gfm", "templates/default.commonmark"),
            ("html", "templates/default.html5"),
            ("html4", "templates/default.html4"),
            ("jats", "templates/default.jats_archiving"),
            ("latex", "templates/default.latex"),
            ("markdown_strict", "templates/default.markdown"),
            ("odt", "templates/default.opendocument"),
        ] {
            let template = default_template(format).map(str::as_bytes);
            assert!(template.is_some(), "{format}");
            assert_eq!(template, data_file(path), "{format}");
        }
    }

    #[test]
    fn formats_without_template_give_none() {
        for format in NO_TEMPLATE {
            assert_eq!(default_template(format), None, "{format}");
        }
    }

    #[test]
    fn inventory_formats_split_into_template_and_none() {
        let inventory = include_str!("../../../spec/inventory/output-formats.json");
        let names: Vec<&str> = inventory
            .lines()
            .filter_map(|line| line.trim().strip_prefix('"')?.split('"').next())
            .collect();
        assert_eq!(names.len(), 77);
        for name in names {
            assert_eq!(
                default_template(name).is_none(),
                NO_TEMPLATE.contains(&name),
                "{name}"
            );
        }
    }

    #[test]
    fn extensions_and_wrong_case_are_not_accepted() {
        assert_eq!(default_template("markdown+smart"), None);
        assert_eq!(default_template("HTML"), None);
        assert_eq!(default_template(""), None);
    }

    #[test]
    fn data_file_finds_partials_and_dzslides() {
        assert!(data_file("templates/common.latex").is_some());
        assert!(data_file("dzslides/template.html").is_some());
        assert_eq!(data_file("templates/missing"), None);
    }

    #[test]
    fn data_file_finds_the_sample_lua_scripts() {
        for (name, functions) in [
            ("init.lua", &["function trace("] as &[&str]),
            ("creole.lua", &["function Reader(", "function Writer("]),
        ] {
            let script = data_file(name)
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                .unwrap_or_default();
            assert!(script.contains("-- SPDX-License-Identifier: MIT\n"));
            for function in functions {
                assert!(script.contains(function), "{name}: {function}");
            }
        }
    }

    #[test]
    fn html_template_starts_as_pandoc_prints_it() {
        let text = default_template("html").unwrap_or_default();
        assert!(text.starts_with("<!DOCTYPE html>"));
    }

    #[test]
    fn formatting_helpers_match_std_fmt() {
        assert_eq!(concat_slices(&["a", "bb", "ccc"]), "abbccc");
        let mut s = String::new();
        push_slices(&mut s, &["x", "y"]);
        push_u64(&mut s, 0);
        push_i64(&mut s, i64::MIN);
        push_usize(&mut s, 42);
        assert_eq!(s, "xy0-922337203685477580842");
        assert_eq!(u64_str(123_456), "123456");
        assert_eq!(i64_str(-7), "-7");
        assert_eq!(usize_str(9), "9");
        s.clear();
        push_u64_padded(&mut s, 7, 4);
        push_hex(&mut s, 0xab, 4, false);
        push_hex(&mut s, 0xab, 2, true);
        assert_eq!(s, "000700abAB");
        assert_eq!(prefix_u64("rId", 12), "rId12");
        assert_eq!(wrap_u64("slide", 3, ".xml"), "slide3.xml");
    }
}
