//! Escapes of text for HTML and for a part of a URL.

/// The quotation marks that [`escape_html_into`] replaces with a character reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quotes {
    /// No quotation mark, for text content.
    None,
    /// `"` as `&quot;`, for a double-quoted attribute value.
    Double,
    /// `"` as `&quot;` and `'` as `&#39;`.
    Both,
}

/// Appends `text` to `out` with `&`, `<`, `>` and the quotation marks that
/// `quotes` selects replaced by character references.
pub fn escape_html_into(text: &str, quotes: Quotes, out: &mut String) {
    let reference = |ch: char| match ch {
        '&' => Some("&amp;"),
        '<' => Some("&lt;"),
        '>' => Some("&gt;"),
        '"' if quotes != Quotes::None => Some("&quot;"),
        '\'' if quotes == Quotes::Both => Some("&#39;"),
        _ => None,
    };
    let mut plain = 0;
    for (i, ch) in text.char_indices() {
        if let Some(entity) = reference(ch) {
            out.push_str(&text[plain..i]);
            out.push_str(entity);
            plain = i + ch.len_utf8();
        }
    }
    out.push_str(&text[plain..]);
}

/// Returns `text` with the replacements of [`escape_html_into`].
pub fn escape_html(text: &str, quotes: Quotes) -> String {
    let mut out = String::with_capacity(text.len());
    escape_html_into(text, quotes, &mut out);
    out
}

/// Appends `text` to `out` with each byte percent-encoded in uppercase hex,
/// except an ASCII letter, an ASCII digit and the bytes of `keep`.
///
/// For example, `percent_encode("a b/c", b"-._~", out)` appends `a%20b%2Fc`.
pub fn percent_encode(text: &str, keep: &[u8], out: &mut String) {
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || keep.contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push('%');
            weavon_data::push_hex(out, u64::from(byte), 2, true);
        }
    }
}
