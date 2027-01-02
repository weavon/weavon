//! Character classes for the words and lines of a page.

/// Characters that name no glyph: controls, the replacement character,
/// noncharacters, and marks that reorder the text around them.
pub(crate) fn unusable(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{fffd}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        || matches!(c, '\u{fdd0}'..='\u{fdef}')
        || u32::from(c) & 0xfffe == 0xfffe
}
/// A private character has a meaning only inside its own font.
pub(crate) fn private(c: char) -> bool {
    matches!(c, '\u{e000}'..='\u{f8ff}') || c >= '\u{f0000}'
}
/// Letters of scripts that run from right to left.
pub(crate) fn right_to_left(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}'
        | '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1efff}')
}
/// Ideographs and kana, which are written without spaces.
pub(crate) fn unspaced(c: char) -> bool {
    matches!(c, '\u{2e80}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ffef}'
        | '\u{20000}'..='\u{3ffff}')
}
