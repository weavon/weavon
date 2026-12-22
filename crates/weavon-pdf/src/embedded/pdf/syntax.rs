use super::*;

/// A number in a content stream or a dictionary, in the form of [`push_num`].
pub(in super::super) struct Num(pub(in super::super) f64);

impl fmt::Display for Num {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut text = String::new();
        push_num(&mut text, self.0);
        f.write_str(&text)
    }
}

/// Appends bytes as a PDF literal string. Bytes outside printable ASCII
/// become octal escapes, so the content stream stays ASCII.
pub(in super::super) fn push_literal(out: &mut String, bytes: &[u8]) {
    out.push('(');
    for &byte in bytes {
        match byte {
            b'(' | b')' | b'\\' => {
                out.push('\\');
                out.push(char::from(byte));
            }
            0x20..=0x7E => out.push(char::from(byte)),
            _ => {
                let _ = write!(out, "\\{byte:03o}");
            }
        }
    }
    out.push(')');
}

/// Returns a PDF text string in UTF-16BE with a byte order mark.
pub(in super::super) fn text_string(text: &str) -> String {
    let mut out = String::from("<FEFF");
    for unit in text.encode_utf16() {
        let _ = write!(out, "{unit:04X}");
    }
    out.push('>');
    out
}

/// Returns a URI as a literal string. Bytes outside visible ASCII become
/// percent escapes, as the URI action requires 7-bit ASCII.
pub(super) fn uri_string(uri: &str) -> String {
    let mut ascii = Vec::with_capacity(uri.len());
    for &byte in uri.trim().as_bytes() {
        if (0x21..=0x7E).contains(&byte) {
            ascii.push(byte);
        } else {
            ascii.extend(format!("%{byte:02X}").bytes());
        }
    }
    let mut out = String::new();
    push_literal(&mut out, &ascii);
    out
}

/// Formats an `i64` in decimal into `out` without `core::fmt`.
#[inline(never)]
pub(crate) fn push_i64(out: &mut String, v: i64) {
    if v < 0 {
        out.push('-');
    }
    push_u64(out, v.unsigned_abs());
}

/// Appends `[x1 y1 x2 y2]` formatted with `push_num`.
#[inline(never)]
pub(crate) fn push_rect(out: &mut String, rect: [f64; 4]) {
    out.push('[');
    for (i, &v) in rect.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        push_num(out, v);
    }
    out.push(']');
}

/// The seconds of 0000-01-01 00:00:00 UTC.
pub(super) const FIRST_SECOND: i64 = -62_167_219_200;

/// The seconds of 9999-12-31 23:59:59 UTC.
pub(super) const LAST_SECOND: i64 = 253_402_300_799;

/// Returns the year, the month, the day and the seconds in the day. The
/// year is from 0 to 9999, as PDF and XMP dates have four digits.
pub(super) fn date_parts(seconds: i64) -> (i64, u8, u8, i64) {
    let seconds = seconds.clamp(FIRST_SECOND, LAST_SECOND);
    let (year, month, day) = civil_date(seconds.div_euclid(86_400));
    (year, month, day, seconds.rem_euclid(86_400))
}

/// Returns a PDF date, `D:YYYYMMDDHHmmSSZ`, in UTC.
pub(in super::super) fn pdf_date(seconds: i64) -> String {
    let (year, month, day, in_day) = date_parts(seconds);
    format!(
        "D:{year:04}{month:02}{day:02}{:02}{:02}{:02}Z",
        in_day / 3600,
        in_day % 3600 / 60,
        in_day % 60
    )
}
