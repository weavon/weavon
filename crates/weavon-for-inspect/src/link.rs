/// Whether a link target is a file on the computer or on a local network.
///
/// A target with no scheme is a relative path, so it is local too.
pub(crate) fn is_local(target: &str) -> bool {
    let target = target.trim().trim_matches('"');
    if target.is_empty() || target.starts_with('#') {
        return false;
    }
    match target.split_once(':') {
        // One letter before the colon is a drive, for example `C:\draft.docx`.
        Some((scheme, _)) if scheme.len() > 1 && is_scheme(scheme) => {
            scheme.eq_ignore_ascii_case("file")
        }
        _ => true,
    }
}

fn is_scheme(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_web_link_is_not_local() {
        for target in [
            "https://example.org",
            "mailto:a@example.org",
            "#claims",
            "tel:123",
            "",
        ] {
            assert!(!is_local(target), "{target}");
        }
        for target in [
            "file:///C:/a.docx",
            "FILE://srv/a",
            "C:\\a.docx",
            "\\\\srv\\a",
            "a.docx",
        ] {
            assert!(is_local(target), "{target}");
        }
    }
}
