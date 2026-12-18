//! Document labels and LaTeX language aliases.

use std::sync::OnceLock;

use crate::blob::{TAG_COUNT, TERM_NAMES, TERM_TAGS, index_text};

type Pair = (&'static str, &'static str);

/// The Babel aliases: a header row, then name and tag.
fn babel_aliases() -> &'static str {
    crate::blob::text(crate::blob::BABEL_ALIASES)
}

static ALIASES: OnceLock<Vec<Pair>> = OnceLock::new();

/// Returns the label table for an exact BCP 47 tag. ASCII case does not matter.
///
/// Each tag has its own stream, so a call decompresses only the labels of
/// its tag, once.
pub fn term_table(tag: &str) -> Option<&'static [Pair]> {
    static TABLES: OnceLock<Box<[OnceLock<Vec<Pair>>]>> = OnceLock::new();
    let tag = tag.to_ascii_lowercase();
    let index = TERM_TAGS
        .binary_search_by(|&(tag_span, _)| index_text(tag_span).cmp(tag.as_str()))
        .ok()?;
    let &(_, slot) = TERM_TAGS.get(index)?;
    let tables = TABLES.get_or_init(|| (0..TAG_COUNT).map(|_| OnceLock::new()).collect());
    let table = tables.get(index)?.get_or_init(|| {
        TERM_NAMES
            .iter()
            .map(|&span| index_text(span))
            .zip(crate::blob::text(usize::from(slot)).split('\n'))
            .collect()
    });
    Some(table.as_slice())
}

/// Returns the BCP 47 tag for an exact Babel or Polyglossia language name.
/// ASCII case does not matter.
pub fn babel_language_tag(name: &str) -> Option<&'static str> {
    let aliases = ALIASES.get_or_init(|| {
        babel_aliases()
            .lines()
            .skip(1)
            .filter_map(|row| row.split_once('\t'))
            .collect()
    });
    let key = name.to_ascii_lowercase();
    let idx = aliases
        .binary_search_by(|&(k, _)| k.cmp(key.as_str()))
        .ok()?;
    Some(aliases[idx].1)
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
        assert_eq!(TERM_TAGS.len(), 107);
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
}
