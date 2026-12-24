//! The script and the text segmentation properties of each character.

pub(crate) mod flags;
#[cfg(test)]
mod source;

use crate::script::ScriptId;

include!(concat!(env!("OUT_DIR"), "/properties.rs"));

fn value(c: char) -> u16 {
    VALUES[RUNS.runs().number(u32::from(c))]
}

/// Returns the [`flags`] of a character.
pub(crate) fn flags(c: char) -> u16 {
    // No character before U+00A9 has a flag.
    if c < '\u{A9}' {
        return 0;
    }
    value(c) & ((1 << flags::BITS) - 1)
}

pub(crate) fn script(c: char) -> ScriptId {
    let number = usize::from(value(c) >> flags::BITS);
    ScriptId::ALL
        .get(number)
        .copied()
        .unwrap_or(ScriptId::Other)
}

#[cfg(test)]
mod tests {
    #[test]
    fn each_character_has_the_properties_of_the_source_ranges() {
        for c in '\0'..=char::MAX {
            let code = u32::from(c);
            assert_eq!(
                super::flags(c),
                super::source::flags_of(code),
                "U+{code:04X}"
            );
            assert_eq!(
                super::script(c),
                super::source::script(code),
                "U+{code:04X}"
            );
        }
    }
}
