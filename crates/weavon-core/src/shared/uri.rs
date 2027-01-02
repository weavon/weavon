//! Percent escapes and the character rules of a URI (RFC 3986).

use std::borrow::Cow;

use weavon_ast::Text;

use super::{is_haskell_space, text_from, text_owned};

/// Returns the value of a hexadecimal digit.
pub fn hex_digit(digit: u8) -> Option<u8> {
    char::from(digit)
        .to_digit(16)
        .and_then(|value| u8::try_from(value).ok())
}

/// Takes one byte of `raw`, or one escape of `mark` and two hexadecimal
/// digits as the byte that it stands for. Any other `mark` is a byte of the text.
pub fn next_escaped_byte(raw: &mut &[u8], mark: u8) -> Option<u8> {
    let (&byte, rest) = raw.split_first()?;
    *raw = rest;
    if byte == mark
        && let [high, low, rest @ ..] = rest
        && let (Some(high), Some(low)) = (hex_digit(*high), hex_digit(*low))
    {
        *raw = rest;
        return Some(high << 4 | low);
    }
    Some(byte)
}

/// Returns the bytes of `text` with each `%XX` escape decoded. Any other `%`
/// stays as it is.
pub fn percent_bytes(text: &str) -> Vec<u8> {
    let mut raw = text.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    while let Some(byte) = next_escaped_byte(&mut raw, b'%') {
        out.push(byte);
    }
    out
}

/// Returns `text` with each `%XX` escape of two hex digits decoded, as the
/// Pandoc `unEscapeString` does. Any other `%` and each `+` stay as they are,
/// and bytes that are not UTF-8 become U+FFFD.
///
/// For example, `percent_decode("a%20b+c%zz")` returns `a b+c%zz`.
pub fn percent_decode(text: &str) -> String {
    String::from_utf8_lossy(&percent_bytes(text)).into_owned()
}

/// Returns `text` with its escapes decoded. Returns `None` for a `%` without
/// two hexadecimal digits, and for bytes that are not UTF-8.
pub fn percent_decode_strict(text: &str) -> Option<String> {
    has_valid_escapes(text)
        .then(|| String::from_utf8(percent_bytes(text)).ok())
        .flatten()
}

/// Tells whether two hexadecimal digits follow each `%` of `text`.
pub fn has_valid_escapes(text: &str) -> bool {
    text.split('%').skip(1).all(|part| {
        let digits = part.as_bytes().first_chunk::<2>();
        digits.is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit))
    })
}

/// Tells whether `text` holds only valid escapes, unreserved characters,
/// sub-delimiters and the bytes of `extra`.
pub fn is_uri_component(text: &str, extra: &[u8]) -> bool {
    has_valid_escapes(text)
        && text.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || b"%-._~!$&'()*+,;=".contains(&byte)
                || extra.contains(&byte)
        })
}

/// Tells whether `authority` has the form `[userinfo@]host[:port]`. The host
/// is a name, or a literal in brackets that `is_literal` accepts.
pub fn is_uri_authority(authority: &str, is_literal: fn(&str) -> bool) -> bool {
    let (user, host) = authority.split_once('@').unwrap_or(("", authority));
    let (is_host, port) = if let Some(rest) = host.strip_prefix('[') {
        let Some((literal, port)) = rest.split_once(']') else {
            return false;
        };
        (is_literal(literal), port)
    } else {
        let (name, port) = host.split_at(host.find(':').unwrap_or(host.len()));
        (is_uri_component(name, b""), port)
    };
    let digits = port.strip_prefix(':').or(port.is_empty().then_some(port));
    is_host
        && is_uri_component(user, b":")
        && digits.is_some_and(|digits| digits.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Tells whether `literal` is an IPv6 address or the `IPvFuture` form.
pub fn is_ip_literal(literal: &str) -> bool {
    let version = literal.strip_prefix('v');
    let Some(future) = version.or_else(|| literal.strip_prefix('V')) else {
        return literal.parse::<std::net::Ipv6Addr>().is_ok();
    };
    future.split_once('.').is_some_and(|(version, address)| {
        !version.is_empty()
            && version.bytes().all(|byte| byte.is_ascii_hexdigit())
            && !address.is_empty()
            && !address.contains('%')
            && is_uri_component(address, b":")
    })
}

/// Appends `text` to `out` with each byte percent-encoded in uppercase hex,
/// except an ASCII letter, an ASCII digit and the bytes of `keep`.
///
/// For example, `percent_encode("a b/c", b"-._~", out)` appends `a%20b%2Fc`.
pub fn percent_encode(text: &str, keep: &[u8], out: &mut String) {
    percent_encode_bytes(text.as_bytes(), keep, out);
}

/// Appends bytes in the form of [`percent_encode`].
pub fn percent_encode_bytes(bytes: &[u8], keep: &[u8], out: &mut String) {
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || keep.contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push('%');
            weavon_data::push_hex(out, u64::from(byte), 2, true);
        }
    }
}

/// Returns `text` with the bytes of each character that `escapes` selects
/// percent-encoded in uppercase hex.
pub fn percent_encode_chars(text: &str, escapes: &dyn Fn(char) -> bool) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        if escapes(ch) {
            percent_encode_bytes(ch.encode_utf8(&mut [0; 4]).as_bytes(), b"", &mut out);
        } else {
            out.push(ch);
        }
    }
    out
}

fn is_unsafe_in_uri(ch: char) -> bool {
    match ch {
        '<' | '>' | '|' | '"' | '{' | '}' | '[' | ']' | '^' | '`' => true,
        '!'..='~' => false,
        _ => is_haskell_space(ch),
    }
}

/// Escapes the characters of a URL that Pandoc escapes, borrowing when unchanged.
pub fn escape_uri_cow(url: &str) -> Cow<'_, str> {
    if !url.contains(is_unsafe_in_uri) {
        return Cow::Borrowed(url);
    }
    Cow::Owned(percent_encode_chars(url, &is_unsafe_in_uri))
}

/// Escapes the characters of a URL that Pandoc escapes.
pub fn escape_uri(url: &str) -> Text {
    match escape_uri_cow(url) {
        Cow::Borrowed(url) => text_from(url),
        Cow::Owned(url) => text_owned(url),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_decode_keeps_what_is_not_an_escape() {
        for (text, decoded) in [
            ("Split%20Images_%E5%B7%A5", "Split Images_工"),
            ("a+b%2Bc", "a+b+c"),
            ("100%25.png", "100%.png"),
            ("100%_done%ZZ%4%", "100%_done%ZZ%4%"),
            ("%2e%2E%2f%5C", "../\\"),
            ("%FF.png", "\u{fffd}.png"),
            ("a%00b", "a\0b"),
            ("%+1", "%+1"),
        ] {
            assert_eq!(percent_decode(text), decoded, "{text}");
        }
    }

    #[test]
    fn strict_decoding_refuses_a_bad_escape_and_bytes_that_are_not_utf8() {
        for (text, decoded) in [
            ("a%20b%C3%A9", Some("a bé")),
            ("a+b", Some("a+b")),
            ("%", None),
            ("%4", None),
            ("%+1", None),
            ("%zz", None),
            ("%FF", None),
        ] {
            assert_eq!(percent_decode_strict(text).as_deref(), decoded, "{text}");
        }
    }

    #[test]
    fn an_authority_has_one_user_part_and_a_port_of_digits() {
        for (authority, valid) in [
            ("", true),
            ("a.b", true),
            ("u:p@host:80", true),
            ("host:", true),
            ("[::1]:80", true),
            ("[v1F.a:b]", true),
            ("[::1]80", false),
            ("[::1", false),
            ("[v.a]", false),
            ("a@b@c", false),
            ("host:8a", false),
            ("ho%2st", false),
            ("ho st", false),
        ] {
            assert_eq!(
                is_uri_authority(authority, is_ip_literal),
                valid,
                "{authority}"
            );
        }
    }

    #[test]
    fn escape_uri_escapes_the_white_space_of_haskell_and_ten_marks() {
        assert_eq!(escape_uri("a b\u{a0}c\u{3000}"), "a%20b%C2%A0c%E3%80%80");
        assert_eq!(escape_uri("<>|\"{}[]^`"), "%3C%3E%7C%22%7B%7D%5B%5D%5E%60");
        for kept in ["é%20#?/\\'", "a\u{85}b\u{2028}c\u{2029}d\u{200b}"] {
            assert_eq!(escape_uri(kept), kept);
        }
    }
}
