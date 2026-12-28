/// Resolves a redirect target `location` against the request URL `base` as an
/// RFC 3986 reference. Returns `None` when `base` has no scheme or `location`
/// contains a space or a control character.
///
/// ```
/// use weavon_core::resolve_redirect;
///
/// let base = "https://example.org/a/b?q";
/// assert_eq!(resolve_redirect(base, "c").as_deref(), Some("https://example.org/a/c"));
/// assert_eq!(resolve_redirect(base, "../d").as_deref(), Some("https://example.org/d"));
/// assert_eq!(resolve_redirect(base, "//other.org/").as_deref(), Some("https://other.org/"));
/// assert_eq!(resolve_redirect(base, "http://x.org").as_deref(), Some("http://x.org"));
/// ```
pub fn resolve_redirect(base: &str, location: &str) -> Option<String> {
    let location = location.trim_matches(|c: char| c == ' ' || c == '\t');
    if location.contains(|c: char| c.is_ascii_control() || c.is_whitespace()) {
        return None;
    }
    let (scheme, after_scheme) = base.split_once("://")?;
    if let Some((target_scheme, _)) = location.split_once(':')
        && !target_scheme.is_empty()
        && target_scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        && target_scheme.starts_with(|c: char| c.is_ascii_alphabetic())
    {
        return Some(location.to_owned());
    }
    if let Some(rest) = location.strip_prefix("//") {
        return Some(weavon_ast::join_text!(scheme, "://", rest));
    }
    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let (authority, base_rest) = after_scheme.split_at(authority_end);
    let base_path_end = base_rest.find(['?', '#']).unwrap_or(base_rest.len());
    let (base_path, base_tail) = base_rest.split_at(base_path_end);
    let base_query = base_tail.split('#').next().unwrap_or_default();
    let origin = weavon_ast::join_text!(scheme, "://", authority);
    let (path, tail) = match location.find(['?', '#']) {
        Some(index) => location.split_at(index),
        None => (location, ""),
    };
    let merged = if path.is_empty() {
        let tail = if tail.is_empty() || tail.starts_with('#') {
            weavon_ast::join_text!(base_query, tail)
        } else {
            tail.to_owned()
        };
        let mut out = String::with_capacity(origin.len() + base_path.len() + tail.len());
        out.push_str(&origin);
        out.push_str(base_path);
        out.push_str(&tail);
        return Some(out);
    } else if path.starts_with('/') {
        path.to_owned()
    } else if base_path.is_empty() {
        weavon_ast::join_text!("/", path)
    } else {
        let directory = base_path.rsplit_once('/').map_or("", |(dir, _)| dir);
        weavon_ast::join_text!(directory, "/", path)
    };
    let clean = remove_dot_segments(&merged);
    let mut out = String::with_capacity(origin.len() + clean.len() + tail.len());
    out.push_str(&origin);
    out.push_str(&clean);
    out.push_str(tail);
    Some(out)
}

/// Removes each `.` and `..` segment of an absolute path, as RFC 3986
/// section 5.2.4 does.
fn remove_dot_segments(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let segments: Vec<&str> = path.split('/').skip(1).collect();
    let last = segments.len().saturating_sub(1);
    let mut ends_with_directory = false;
    for (index, segment) in segments.iter().enumerate() {
        ends_with_directory = false;
        match *segment {
            "." => ends_with_directory = index == last,
            ".." => {
                out.pop();
                ends_with_directory = index == last;
            }
            other => out.push(other),
        }
    }
    let mut result = String::with_capacity(path.len());
    for segment in &out {
        result.push('/');
        result.push_str(segment);
    }
    if ends_with_directory || result.is_empty() {
        result.push('/');
    }
    result
}
