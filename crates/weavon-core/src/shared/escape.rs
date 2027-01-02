//! Escapes of text for HTML and for a part of a URL.

use weavon_ast::slicing::SliceExt as _;

use super::percent_decode;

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
            out.push_str(text.at(plain..i));
            out.push_str(entity);
            plain = i + ch.len_utf8();
        }
    }
    out.push_str(text.at(plain..));
}

/// Returns `text` with the replacements of [`escape_html_into`].
pub fn escape_html(text: &str, quotes: Quotes) -> String {
    let mut out = String::with_capacity(text.len());
    escape_html_into(text, quotes, &mut out);
    out
}

/// A dot anywhere after the last slash counts, even in a hidden file or a URL query.
pub fn has_image_extension(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .is_some_and(|name| name.contains('.'))
}

/// The image source that the LaTeX, ConTeXt and Texinfo writers print, as
/// TeX reads a file name: `url` with its escapes decoded, or `url` as it is
/// when it starts with a known URI scheme such as `https:` or `file:`.
///
/// For example, `a%20b.png` gives `a b.png`, and `zzz:a%20b.png` gives
/// `zzz:a b.png` because `zzz` is no known scheme.
pub fn image_file_name(url: &str) -> String {
    let keeps_url = url
        .split_once(':')
        .is_some_and(|(scheme, _)| super::is_uri_scheme(scheme));
    if keeps_url {
        url.to_owned()
    } else {
        percent_decode(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_file_name_keeps_a_url_with_a_known_scheme() {
        for (url, name) in [
            ("./a%20b/1.png", "./a b/1.png"),
            ("C:/a%20b.png", "C:/a b.png"),
            ("//h/a%20b.png", "//h/a b.png"),
            ("zzz:a%20b.png", "zzz:a b.png"),
            ("file:a%20b.png", "file:a%20b.png"),
            ("https://x.test/a%20b.png", "https://x.test/a%20b.png"),
        ] {
            assert_eq!(image_file_name(url), name, "{url}");
        }
    }
}
