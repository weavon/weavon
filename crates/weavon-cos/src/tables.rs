//! The lookup tables of `data`, which the build script packs.

weavon_data::named_texts!();

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_table_has_the_rows_of_its_source() {
        for (id, source, separator) in [
            (NAMES_SYNTAX, include_str!("../data/names_syntax.txt"), " "),
            (XMP_SCHEMAS, include_str!("../data/xmp_schemas.txt"), "\n"),
            (
                XMP_STRUCTURES,
                include_str!("../data/xmp_structures.txt"),
                "\n",
            ),
            (
                XMP_VALUE_TYPES,
                include_str!("../data/xmp_value_types.txt"),
                " ",
            ),
            (GLYPH_TEXT, include_str!("../data/glyph_text.txt"), ""),
            (CMAP_SYNTAX, include_str!("../data/cmap_syntax.txt"), " "),
            (
                INFLECTION_SUFFIXES,
                include_str!("../data/inflection_suffixes.txt"),
                " ",
            ),
            (
                COMPOUND_PAIRS,
                include_str!("../data/compound_pairs.txt"),
                " ",
            ),
            (
                COMPOUND_PREFIXES,
                include_str!("../data/compound_prefixes.txt"),
                " ",
            ),
        ] {
            let rows: Vec<&str> = source
                .lines()
                .filter(|row| !row.is_empty() && !row.starts_with('#'))
                .collect();
            assert_eq!(get(id), rows.join(separator));
        }
        assert_eq!(get(usize::MAX), "");
    }
}
