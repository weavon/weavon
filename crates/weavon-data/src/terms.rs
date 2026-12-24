//! Document labels and LaTeX language aliases.

use std::sync::OnceLock;

use crate::blob;

type Pair = (&'static str, &'static str);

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
}
