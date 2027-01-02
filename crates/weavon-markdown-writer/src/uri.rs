//! URI validation for Markdown autolinks.

/// Returns the text that an autolink would display.
pub fn autolink_label(url: &str) -> Option<&str> {
    let (scheme, body) = url.split_once(':')?;
    if !weavon_core::shared::is_uri_scheme(scheme) {
        return None;
    }
    let (path, fragment) = body.split_once('#').unwrap_or((body, ""));
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let sub_delims = "!$&'()*+,;=";
    if !valid_chars(fragment, "!$&'()*+,;=:@/?") || !valid_chars(query, "!$&'()*+,;=:@/?") {
        return None;
    }
    let path = if let Some(authority_and_path) = path.strip_prefix("//") {
        let (authority, path) = authority_and_path
            .split_once('/')
            .unwrap_or((authority_and_path, ""));
        let host_port = if let Some((user, host_port)) = authority.split_once('@') {
            if !valid_chars(user, "!$&'()*+,;=:") {
                return None;
            }
            host_port
        } else {
            authority
        };
        let (host, port) = host_port.split_once(':').unwrap_or((host_port, ""));
        if !valid_chars(host, sub_delims) || !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        path
    } else {
        path
    };
    if !valid_chars(path, "!$&'()*+,;=:@/") {
        return None;
    }
    Some(if scheme == "mailto" { body } else { url })
}

fn valid_chars(text: &str, delimiters: &str) -> bool {
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '%' {
            if !chars.next().is_some_and(|h| h.is_ascii_hexdigit())
                || !chars.next().is_some_and(|h| h.is_ascii_hexdigit())
            {
                return false;
            }
        } else if !(c.is_ascii_alphanumeric()
            || "-._~".contains(c)
            || delimiters.contains(c)
            || !c.is_ascii() && !c.is_control() && !c.is_whitespace())
        {
            return false;
        }
    }
    true
}
