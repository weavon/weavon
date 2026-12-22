//! The language of a code block, as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> chooses it.
//!
//! Each class gives a language: a highlighting language name stays as
//! written, and a file extension gives the lower-case name of its language.
//! The first language wins, and a block without one has an empty language.
//! For example, `{.numberLines .py}` gives `python`.
//!
//! The tables come from oracle probes: one TEI code block for each language
//! of `pandoc --list-highlight-languages`, each file extension of the
//! `weavon-highlight` definitions and common extensions, in lower case and
//! with a capital first letter. An extension outside these probes has no
//! language here.

/// Returns the language of the first class that has one.
pub(super) fn known_language(classes: &[weavon_ast::Text]) -> &str {
    let table = weavon_data::cold::get(weavon_data::cold::XMLFORMATS_LANGUAGES);
    let (names, exts) = table.split_once("\n\n").unwrap_or((table, ""));
    for class in classes {
        let lower = class.to_ascii_lowercase();
        if names.lines().any(|name| name == lower) {
            return class.as_str();
        }
        for line in exts.lines() {
            if let Some((ext, lang)) = line.split_once('\t')
                && ext == lower
            {
                return lang;
            }
        }
    }
    ""
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_table_matches_pre_pack_fingerprint() {
        let table = weavon_data::cold::get(weavon_data::cold::XMLFORMATS_LANGUAGES);
        let (names, exts) = table.split_once("\n\n").expect("table split");
        let name_list: Vec<&str> = names.lines().collect();
        assert!(name_list.windows(2).all(|w| w[0] < w[1]));
        let mut nfp: u64 = 0xcbf2_9ce4_8422_2325;
        for s in name_list {
            assert_eq!(known_language(&[weavon_ast::Text::new(s)]), s);
            for byte in s.bytes().chain([0xFF]) {
                nfp = (nfp ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        assert_eq!(nfp, 0x1ce1_0bdf_423f_af3b);
        let mut efp: u64 = 0xcbf2_9ce4_8422_2325;
        for line in exts.lines() {
            let (ks, vs) = line.split_once('\t').expect("ext pair");
            assert_eq!(known_language(&[weavon_ast::Text::new(ks)]), vs);
            for byte in ks.bytes().chain([0xFF]).chain(vs.bytes()).chain([0xFF]) {
                efp = (efp ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        assert_eq!(efp, 0x6b3c_244a_5f99_3c38);
        let classes = |items: &[&str]| {
            items
                .iter()
                .map(|&item| weavon_ast::Text::new(item))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            known_language(&classes(&["numberLines", "python"])),
            "python"
        );
        assert_eq!(known_language(&classes(&["Python"])), "Python");
        assert_eq!(known_language(&classes(&["py", "rust"])), "python");
        assert_eq!(known_language(&classes(&["cpp"])), "c++");
        assert_eq!(known_language(&classes(&["foo"])), "");
        assert_eq!(known_language(&[]), "");
    }
}
