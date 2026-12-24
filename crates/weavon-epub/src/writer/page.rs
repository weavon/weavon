use weavon_core::shared::{Quotes, escape_html_into};

#[derive(Default)]
pub(super) struct Page {
    pub path: String,
    pub text: String,
    /// The place of the page body in the text. The places of the links count
    /// from here.
    pub body: usize,
    pub math: bool,
    pub svg: bool,
    pub script: bool,
    pub links: Vec<Link>,
}

impl Page {
    pub(super) fn new(path: &str, text: String) -> Self {
        Self {
            path: path.into(),
            text,
            ..Self::default()
        }
    }
}

/// A link attribute to a place in the book, for example to the page
/// `text/ch001.xhtml` and the fragment `#one`.
pub(super) struct Link {
    pub start: usize,
    pub end: usize,
    pub name: &'static str,
    pub page: String,
    pub fragment: String,
}

pub(super) fn attribute(out: &mut String, key: &str, value: &str) {
    weavon_data::push3(out, " ", key, "=\"");
    escape_html_into(value, Quotes::Double, out);
    out.push('"');
}

/// Returns the identifier in a form that EPUB permits. EPUB 2 needs an XML
/// name without a colon. EPUB 3 needs text that a URL can hold.
pub(super) fn identifier(id: &str, modern: bool) -> String {
    if id.starts_with(|c: char| c.is_ascii_alphabetic())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
    {
        return id.to_owned();
    }
    let mut out = String::with_capacity(id.len());
    if !modern && id.starts_with(|c: char| !c.is_alphabetic() && c != '_') {
        out.push_str("id_");
    }
    for c in id.trim().chars() {
        let permitted = if modern {
            !c.is_whitespace() && !c.is_control() && !"\"#%<>\\^`{|}".contains(c)
        } else {
            c.is_alphanumeric() || matches!(c, '-' | '_' | '.')
        };
        if permitted {
            out.push(c);
        } else {
            out.push('_');
            weavon_data::push_hex(&mut out, u64::from(u32::from(c)), 2, false);
        }
    }
    out
}
