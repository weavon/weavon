//! Document labels and LaTeX language aliases.

use std::sync::OnceLock;

use crate::blob;

type Pair = (&'static str, &'static str);

/// Candidate BCP 47 tags for looking up a document translation table, in
/// fallback order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LangTagLookup {
    /// The canonical BCP 47 tag, for example `sr-Latn-RS` or `fr-CA`.
    pub full: String,
    /// The primary language subtag (including any extended language subtags),
    /// for example `sr` or `fr`.
    pub base: String,
    /// Ordered, deduplicated candidate tags to try against translation tables.
    pub candidates: Vec<String>,
}

/// Parses a BCP 47 language tag and returns ordered fallback candidates for
/// translation lookup.
///
/// Subtags are separated by `-` or `_`, parsing stops at the first whitespace
/// character, and trailing tokens after the last valid subtag are ignored.
/// When `native_zh_fallback` is `true`, Chinese tags without an explicit
/// script fall back to `zh-Hant` for `TW`, `HK`, and `MO` regions and
/// `zh-Hans` otherwise. Returns `None` when `tag` does not begin with a valid
/// BCP 47 language subtag.
#[inline(never)]
pub fn lang_candidates(tag: &str, native_zh_fallback: bool) -> Option<LangTagLookup> {
    let text = tag.split(char::is_whitespace).next().unwrap_or("");
    let tokens: Vec<&str> = text.split(['-', '_']).collect();
    let mut index = 0;

    let take = |index: &mut usize, accept: fn(&str) -> bool| -> Option<&str> {
        let token = *tokens.get(*index)?;
        accept(token).then(|| {
            *index += 1;
            token
        })
    };

    let base = if let Some(primary) = take(&mut index, is_primary_2_3) {
        let mut language = primary.to_ascii_lowercase();
        for _ in 0..3 {
            match take(&mut index, is_alpha_3) {
                Some(ext) => push_lower(&mut language, ext),
                None => break,
            }
        }
        language
    } else {
        take(&mut index, is_primary_4_8)?.to_ascii_lowercase()
    };

    let script = take(&mut index, is_alpha_4).map(title_case);
    let region = take(&mut index, is_region).map(str::to_ascii_uppercase);

    let mut full = base.clone();
    if let Some(script) = &script {
        push_raw(&mut full, script);
    }
    if let Some(region) = &region {
        push_raw(&mut full, region);
    }
    while let Some(variant) = take(&mut index, is_variant) {
        push_lower(&mut full, variant);
    }
    while let Some(singleton) = take(&mut index, is_singleton) {
        push_lower(&mut full, singleton);
        while let Some(attribute) = take(&mut index, is_alnum_3_8) {
            push_lower(&mut full, attribute);
        }
        while let Some(key) = take(&mut index, is_alpha_2) {
            push_raw(&mut full, key);
            while let Some(value) = take(&mut index, is_alnum_3_8) {
                push_raw(&mut full, value);
            }
        }
    }

    let mut candidates = Vec::with_capacity(4);
    candidates.push(full.clone());
    if let Some(script) = &script {
        let base_script = crate::concat3(&base, "-", script);
        if !candidates.contains(&base_script) {
            candidates.push(base_script);
        }
    } else if native_zh_fallback && base.eq_ignore_ascii_case("zh") {
        let likely = match region.as_deref() {
            Some("TW" | "HK" | "MO") => "zh-Hant",
            _ => "zh-Hans",
        };
        if !candidates.iter().any(|c| c == likely) {
            candidates.push(likely.to_owned());
        }
    }
    if !candidates.contains(&base) {
        candidates.push(base.clone());
    }

    Some(LangTagLookup {
        full,
        base,
        candidates,
    })
}

/// Resolves the embedded label table for a BCP 47 language tag, trying
/// fallback candidates from [`lang_candidates`] against [`term_table`].
pub fn resolve_term_table(tag: &str, native_zh_fallback: bool) -> Option<&'static [Pair]> {
    let lookup = lang_candidates(tag, native_zh_fallback)?;
    lookup.candidates.iter().find_map(|tag| term_table(tag))
}

fn is_alphas(token: &str, low: usize, high: usize) -> bool {
    (low..=high).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_alphabetic())
}

fn is_alnums(token: &str) -> bool {
    token.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn is_primary_2_3(token: &str) -> bool {
    is_alphas(token, 2, 3)
}

fn is_primary_4_8(token: &str) -> bool {
    is_alphas(token, 4, 8)
}

fn is_alpha_2(token: &str) -> bool {
    is_alphas(token, 2, 2)
}

fn is_alpha_3(token: &str) -> bool {
    is_alphas(token, 3, 3)
}

fn is_alpha_4(token: &str) -> bool {
    is_alphas(token, 4, 4)
}

fn is_region(token: &str) -> bool {
    is_alphas(token, 2, 2) || (token.len() == 3 && token.bytes().all(|b| b.is_ascii_digit()))
}

fn is_variant(token: &str) -> bool {
    ((5..=8).contains(&token.len()) && is_alnums(token))
        || (token.len() == 4
            && is_alnums(token)
            && token.bytes().next().is_some_and(|b| b.is_ascii_digit()))
}

fn is_singleton(token: &str) -> bool {
    token.len() == 1 && is_alnums(token)
}

fn is_alnum_3_8(token: &str) -> bool {
    (3..=8).contains(&token.len()) && is_alnums(token)
}

fn push_raw(dst: &mut String, token: &str) {
    dst.push('-');
    dst.push_str(token);
}

fn push_lower(dst: &mut String, token: &str) {
    dst.push('-');
    for byte in token.bytes() {
        dst.push(byte.to_ascii_lowercase() as char);
    }
}

fn title_case(token: &str) -> String {
    let mut out = String::with_capacity(token.len());
    for (index, byte) in token.bytes().enumerate() {
        let ch = if index == 0 {
            byte.to_ascii_uppercase()
        } else {
            byte.to_ascii_lowercase()
        };
        out.push(ch as char);
    }
    out
}

/// Returns the label table for an exact BCP 47 tag. ASCII case does not matter.
///
/// The first request for a tag builds its label table from the shared text.
pub fn term_table(tag: &str) -> Option<&'static [Pair]> {
    static TABLES: OnceLock<Box<[OnceLock<Vec<Pair>>]>> = OnceLock::new();
    let index = blob::LABEL_TAGS
        .split('\n')
        .position(|known| known.eq_ignore_ascii_case(tag))?;
    let tables = TABLES.get_or_init(|| {
        (0..blob::LABEL_TAG_COUNT)
            .map(|_| OnceLock::new())
            .collect()
    });
    let table = tables.get(index)?.get_or_init(|| {
        let labels = blob::text(blob::LABELS + index);
        blob::LABEL_TERMS
            .split('\n')
            .zip(labels.split('\n'))
            .collect()
    });
    Some(table)
}

/// Returns the BCP 47 tag for an exact Babel or Polyglossia language name.
/// ASCII case does not matter.
pub fn babel_language_tag(name: &str) -> Option<&'static str> {
    let mut rows = blob::text(blob::BABEL_ALIASES).split('\n');
    rows.find_map(|row| {
        let (alias, tag) = row.split_once('\t')?;
        alias.eq_ignore_ascii_case(name).then_some(tag)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn term_tables_match_exact_tags_ignoring_ascii_case() {
        for (tag, figure) in [("en", "Figure"), ("de", "Abbildung"), ("sr-Latn", "Slika")] {
            let table = term_table(tag).unwrap();
            assert_eq!(table.len(), 26);
            assert!(table.contains(&("Figure", figure)));
            assert_eq!(term_table(&tag.to_ascii_uppercase()), Some(table));
        }
        assert!(term_table("de-DE").is_none());
        assert!(term_table("unknown").is_none());
    }

    /// The rows of `data/terms.tsv` without the header: tag, term and value.
    fn source_rows() -> Vec<[String; 3]> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/terms.tsv");
        let source = std::fs::read_to_string(path).unwrap_or_default();
        source
            .lines()
            .skip(1)
            .map(|row| {
                let mut cells = row.split('\t').map(str::to_owned);
                [(); 3].map(|()| cells.next().unwrap_or_default())
            })
            .collect()
    }

    #[test]
    fn term_tables_give_each_row_of_the_source_in_order() {
        let rows = source_rows();
        assert_eq!(rows.len(), 107 * 26);
        let mut tags: Vec<&str> = rows.iter().map(|[tag, ..]| tag.as_str()).collect();
        tags.dedup();
        assert_eq!(tags.len(), 107);
        for tag in tags {
            let expected: Vec<(&str, &str)> = rows
                .iter()
                .filter(|[row_tag, ..]| row_tag == tag)
                .map(|[_, term, value]| (term.as_str(), value.as_str()))
                .collect();
            assert_eq!(
                term_table(tag).map(<[Pair]>::to_vec),
                Some(expected),
                "{tag}"
            );
        }
    }

    #[test]
    fn term_tables_cover_the_pandoc_tags_with_all_labels() {
        let rows = source_rows();
        let tags: std::collections::BTreeSet<_> =
            rows.iter().map(|[tag, ..]| tag.as_str()).collect();
        assert_eq!(tags.len(), 107);
        for tag in ["zh", "de-AT", "de-CH"] {
            assert!(!tags.contains(tag), "{tag}");
            assert!(term_table(tag).is_none(), "{tag}");
        }
        let keys: Vec<_> = term_table("en").unwrap().iter().map(|(k, _)| *k).collect();
        assert_eq!(keys.len(), 26);
        for tag in tags {
            let table = term_table(tag).unwrap();
            let names: Vec<_> = table.iter().map(|(k, _)| *k).collect();
            assert_eq!(names, keys, "{tag}");
            assert!(table.iter().all(|(_, value)| !value.is_empty()), "{tag}");
        }
    }

    #[test]
    fn babel_aliases_match_exact_names_ignoring_ascii_case() {
        for (alias, tag) in [
            ("german", "de"),
            ("ngerman", "de"),
            ("french", "fr"),
            ("serbian", "sr"),
            ("swissgerman", "de-CH"),
        ] {
            assert_eq!(babel_language_tag(alias), Some(tag));
            assert_eq!(babel_language_tag(&alias.to_ascii_uppercase()), Some(tag));
        }
        assert!(babel_language_tag("unknown").is_none());
    }

    #[test]
    fn lang_candidates_normalize_bcp47_and_resolve_tables() {
        let sr = lang_candidates("sr_latn_rs", false).unwrap();
        assert_eq!(sr.full, "sr-Latn-RS");
        assert_eq!(sr.base, "sr");
        assert_eq!(sr.candidates, ["sr-Latn-RS", "sr-Latn", "sr"]);

        let fr = lang_candidates("fr-CA", false).unwrap();
        assert_eq!(fr.full, "fr-CA");
        assert_eq!(fr.base, "fr");
        assert_eq!(fr.candidates, ["fr-CA", "fr"]);

        let zh_native = lang_candidates("zh-TW", true).unwrap();
        assert_eq!(zh_native.candidates, ["zh-TW", "zh-Hant", "zh"]);
        let zh_compat = lang_candidates("zh-TW", false).unwrap();
        assert_eq!(zh_compat.candidates, ["zh-TW", "zh"]);

        for (tag, native, expected_abstract) in [
            ("fr", false, "Résumé"),
            ("fr-CA", false, "Résumé"),
            ("fr_CA", true, "Résumé"),
            ("de-DE", false, "Zusammenfassung"),
            ("es-419", false, "Resumen"),
            ("sr-Latn-RS", false, "Sažetak"),
            ("zh-CN", true, "摘要"),
            ("zh-TW", true, "摘要"),
        ] {
            let table = resolve_term_table(tag, native).unwrap();
            assert!(
                table.contains(&("Abstract", expected_abstract)),
                "{tag} ({native}): {table:?}"
            );
        }
        assert!(resolve_term_table("zh-CN", false).is_none());
        assert!(resolve_term_table("xx-ZZ", true).is_none());
        for bad in ["", "@@", "1234", "a", "abcdefghi"] {
            assert!(lang_candidates(bad, true).is_none(), "{bad}");
        }
    }
}
