//! The TeX of each character in a Word equation (OMML), as Pandoc writes it.
//!
//! `tools/math-parity/omml_table.py` writes the table from the oracle.

use crate::gather::Put as _;
use std::sync::OnceLock;

/// The space around a character of a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spacing {
    /// No space, for example `ab`.
    None,
    /// A space on each side, for example `a + b`.
    Spaced,
    /// The TeX is in braces, for example `x{\mathbb{R}}`.
    Grouped,
}

/// The TeX of one character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CharTex {
    /// The TeX of the character in the text of a run.
    pub run: &'static str,
    /// The TeX of the character in an attribute, for example a delimiter.
    pub attribute: &'static str,
    /// The space around the character in a run.
    pub spacing: Spacing,
    /// The TeX in a run is a control sequence: a letter or a digit after it
    /// takes a space.
    pub control: bool,
    /// A delimiter around the character needs `\left` and `\right`.
    pub big: bool,
    /// A large operator: a lower limit is a subscript.
    pub operator: bool,
}

/// Returns the TeX of `ch`. A character with no entry is itself in both
/// places, with no space and no flag.
pub fn char_tex(ch: char) -> Option<CharTex> {
    static TABLE: OnceLock<Vec<(char, CharTex)>> = OnceLock::new();
    let table = TABLE.get_or_init(parse);
    let index = table.binary_search_by_key(&ch, |&(key, _)| key).ok()?;
    table.get(index).map(|&(_, tex)| tex)
}

/// Reads the rows, which are in the order of the characters.
fn parse() -> Vec<(char, CharTex)> {
    let text = crate::cold_tables::get(crate::cold_tables::OMML_TEX);
    let mut fields = text.split('\0');
    let mut table = Vec::new();
    let mut next = None;
    while let (Some(key), Some(run), Some(flags), Some(attribute)) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    {
        // An empty key is the character after the key of the row before.
        // `omit_next_keys` in `build.rs` empties it.
        let Some(ch) = key.chars().next().or(next) else {
            continue;
        };
        next = char::from_u32(u32::from(ch) + 1);
        let spacing = if flags.contains('s') {
            Spacing::Spaced
        } else if flags.contains('g') {
            Spacing::Grouped
        } else {
            Spacing::None
        };
        table.put((
            ch,
            CharTex {
                run,
                attribute: if attribute.is_empty() { run } else { attribute },
                spacing,
                control: flags.contains('c'),
                big: flags.contains('b'),
                operator: flags.contains('o'),
            },
        ));
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_the_data_file() {
        let text = include_str!("../cold_tables/omml_tex.txt").replace("\r\n", "\n");
        let fields: Vec<&str> = text.split('\0').collect();
        let mut rows = 0;
        for [key, run, ..] in fields.as_chunks::<4>().0 {
            let tex = char_tex(key.parse().expect("one character")).expect("a row");
            assert_eq!(tex.run, *run);
            rows += 1;
        }
        assert_eq!(parse().len(), rows);
    }

    #[test]
    fn the_table_holds_the_oracle_names() {
        let sum = char_tex('∑').expect("sum");
        assert_eq!(sum.run, "\\sum");
        assert!(sum.operator);
        assert_eq!(char_tex('≤').map(|t| t.spacing), Some(Spacing::Spaced));
        assert_eq!(char_tex('ℝ').map(|t| t.spacing), Some(Spacing::Grouped));
        assert_eq!(
            char_tex('′').map(|t| (t.run, t.attribute)),
            Some(("'", "\\prime"))
        );
        assert!(char_tex('(').is_some_and(|t| t.big));
        assert_eq!(char_tex('x'), None);
        assert_eq!(
            char_tex('\u{FE00}').map(|t| (t.run, t.control, t.big)),
            Some(("", false, true))
        );
    }
}
