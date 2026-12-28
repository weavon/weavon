//! URI schemes accepted by <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
//!
//! The 268 schemes come from black-box autolink probes of Pandoc.
//! Every scheme except `gemini` is also in the 267-scheme list of
//! `commonmark-extensions` 0.2.7.3 (`RebaseRelativePaths.hs`).
//!
//! The file also holds the URL tests [`is_scheme_url`], [`is_data_uri`] and
//! [`is_non_local_url`].

use super::name_lists::{SCHEMES, has_name};

/// Returns `true` when `scheme` is a known URI scheme.
///
/// Matches ASCII letters without regard to case.
pub fn is_uri_scheme(scheme: &str) -> bool {
    has_name(SCHEMES, &scheme.to_ascii_lowercase())
}

/// Returns `true` when `url`, with its outer white space trimmed, does not name
/// a local file. Examples are an empty URL, a fragment (`#a`), a network path
/// (`//host`), and a URL that starts with a scheme of two or more characters
/// and a colon (`http:`, `mailto:`).
pub fn is_non_local_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
        return true;
    }
    trimmed.split_once(':').is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    })
}

/// Returns `true` for a URL with a scheme of two or more characters and `://`,
/// for example `https://x.test/a.csl`.
pub fn is_scheme_url(value: &str) -> bool {
    value.split_once("://").is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}

/// Returns `true` for a `data:` URI, for example `data:image/png;base64,AA==`.
/// A file name such as `data:notes.md` has no comma, so it is not a URI.
pub fn is_data_uri(value: &str) -> bool {
    value
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:"))
        && value.contains(',')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::{name_lists::names, packed::fingerprint};

    #[test]
    fn schemes_table_matches_pre_pack_fingerprint() {
        let schemes: Vec<&str> = names(SCHEMES).lines().collect();
        assert_eq!(schemes.len(), 268);
        assert!(schemes.windows(2).all(|pair| pair[0] < pair[1]));
        let all = schemes.iter().copied();
        assert_eq!(fingerprint(all.clone()), 0xd647_64ff_0367_787f);
        assert_eq!(
            fingerprint(all.filter(|&scheme| scheme != "gemini")),
            0x8841_da25_ecb8_6cef
        );
        for scheme in &schemes {
            assert!(is_uri_scheme(scheme), "{scheme}");
            assert!(is_uri_scheme(&scheme.to_ascii_uppercase()), "{scheme}");
        }
        for miss in [
            "",
            "foo",
            "http:",
            "gemini2",
            "zzz",
            "0",
            "aaa\naaas",
            "\n",
            "\0",
        ] {
            assert!(!is_uri_scheme(miss), "{miss}");
        }
    }
}
