use super::*;

/// Each class with its `listings` name, without regard to the case of the class.
fn listings_rows() -> impl Iterator<Item = (&'static str, &'static str)> {
    crate::lang::listings_table()
        .split(' ')
        .map(|row| row.split_once('=').unwrap_or((row, row)))
}

/// Returns the `listings` language of the first class that has one.
pub(crate) fn listings_language(attr: &Attr) -> Option<&'static str> {
    attr.classes.iter().find_map(|class| {
        listings_rows()
            .find(|(known, _)| known.eq_ignore_ascii_case(class))
            .map(|(_, name)| name)
    })
}

pub(crate) fn listings_attributes(attr: &Attr) -> impl Iterator<Item = (&str, &str)> {
    attr.attributes.iter().filter_map(|(key, value)| {
        (!weavon_ast::is_name!(key.as_str(), "exports" | "tangle" | "results"))
            .then_some((key.as_str(), value.as_str()))
    })
}

/// Splits code into lines. A final newline gives no empty line.
pub(super) fn code_lines(code: &str) -> impl Iterator<Item = &str> {
    code.strip_suffix('\n').unwrap_or(code).split('\n')
}

/// Returns `true` for the classes that ask for line numbers.
pub(crate) fn has_number_lines(attr: &Attr) -> bool {
    attr.has_class("numberLines") || attr.has_class("number-lines")
}

/// Returns `true` when the highlighter knows the language name.
pub(crate) fn is_known_language(name: &str) -> bool {
    !name.eq_ignore_ascii_case("alert")
        && weavon_data::cold::get(weavon_data::cold::PROGRAM_INFO_HIGHLIGHT_LANGUAGES)
            .lines()
            .any(|known| known.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_tables_match_their_fingerprints() {
        let mut fp: u64 = 0xcbf2_9ce4_8422_2325;
        for name in weavon_data::cold::get(weavon_data::cold::PROGRAM_INFO_HIGHLIGHT_LANGUAGES)
            .lines()
            .filter(|name| *name != "alert")
        {
            assert!(is_known_language(name), "{name}");
            for byte in name.bytes().chain([0xFF]) {
                fp = (fp ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        assert!(!is_known_language("alert"));
        assert_eq!(fp, 0xc01e_7ec8_9366_7429);
        let mut lfp: u64 = 0xcbf2_9ce4_8422_2325;
        for (class, name) in listings_rows() {
            let class = class.to_ascii_lowercase();
            let attr = Attr::new("", vec![weavon_ast::Text::new(&class)], vec![]);
            assert_eq!(listings_language(&attr), Some(name));
            for byte in class
                .bytes()
                .chain([0xFF])
                .chain(name.bytes())
                .chain([0xFF])
            {
                lfp = (lfp ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        assert_eq!(lfp, 0x0124_1fd0_ecc2_63a8);
        assert!(is_known_language("Python"));
        assert!(!is_known_language("zzzz"));
    }
}
