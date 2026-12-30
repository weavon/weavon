use weavon_ast::Inline;

pub(super) fn bare_link<'a>(label: &'a [Inline], url: &str) -> Option<&'a str> {
    let [Inline::Str(text)] = label else {
        return None;
    };
    let address = url.strip_prefix("mailto:").unwrap_or(url);
    (text == address && is_uri(url)).then_some(text)
}

/// The host is a name, never an IP literal.
#[inline(never)]
fn is_uri(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once(':') else {
        return false;
    };
    let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let path = match rest.strip_prefix("//") {
        Some(rest) => {
            let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
            let (user, host) = authority.split_once('@').unwrap_or(("", authority));
            let (host, port) = host.split_once(':').unwrap_or((host, ""));
            if !uri_text(user, ":")
                || !uri_text(host, "")
                || !port.bytes().all(|b| b.is_ascii_digit())
            {
                return false;
            }
            path
        }
        None => rest,
    };
    weavon_core::shared::is_uri_scheme(scheme)
        && uri_text(path, ":@/")
        && uri_text(query, ":@/?")
        && uri_text(fragment, ":@/?")
}

const UNRESERVED_MARKS: &str = "-._~";

const SUB_DELIMITERS: &str = "!$&'()*+,;=";

fn uri_text(text: &str, extra: &str) -> bool {
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        let valid = if c == '%' {
            chars.next().is_some_and(|h| h.is_ascii_hexdigit())
                && chars.next().is_some_and(|h| h.is_ascii_hexdigit())
        } else {
            c.is_ascii_alphanumeric()
                || !c.is_ascii()
                || UNRESERVED_MARKS.contains(c)
                || SUB_DELIMITERS.contains(c)
                || extra.contains(c)
        };
        if !valid {
            return false;
        }
    }
    true
}
