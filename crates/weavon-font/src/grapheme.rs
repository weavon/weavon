pub(crate) mod classes;
#[cfg(test)]
mod source;

include!(concat!(env!("OUT_DIR"), "/grapheme.rs"));

pub(crate) fn class(c: char) -> u8 {
    GRAPHEME_BREAK.runs().number(u32::from(c)) as u8
}

pub(crate) fn is_extended_pictographic(c: char) -> bool {
    class(c) == classes::EXT_PICT
}

pub(crate) fn is_indic_linker(c: char) -> bool {
    matches!(
        c,
        '\u{094D}' | '\u{09CD}' | '\u{0ACD}' | '\u{0B4D}' | '\u{0C4D}' | '\u{0D4D}'
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn each_character_has_the_grapheme_class_of_the_source_ranges() {
        for c in '\0'..=char::MAX {
            let code = u32::from(c);
            assert_eq!(
                super::class(c),
                super::source::class_of(code),
                "U+{code:04X}"
            );
        }
    }
}
