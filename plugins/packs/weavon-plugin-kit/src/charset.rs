use weavon_plugin_sdk::Failure;

const CP437_HIGH: [char; 128] = [
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', 'É', 'æ', 'Æ',
    'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', 'á', 'í', 'ó', 'ú', 'ñ', 'Ñ',
    'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»', '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕',
    '╣', '║', '╗', '╝', '╜', '╛', '┐', '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦',
    '╠', '═', '╬', '╧', '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐',
    '▀', 'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩', '≡', '±',
    '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²', '■', '\u{A0}',
];

pub(crate) fn cp437(bytes: &[u8]) -> Result<String, Failure> {
    let char_of = |&byte: &u8| {
        let high = usize::from(byte).checked_sub(0x80);
        let high = high.and_then(|high| CP437_HIGH.get(high));
        high.copied().unwrap_or(char::from(byte))
    };
    let len = bytes.iter().map(|byte| char_of(byte).len_utf8()).sum();
    let mut text = String::new();
    text.try_reserve_exact(len).map_err(|_| Failure::Limit)?;
    text.extend(bytes.iter().map(char_of));
    Ok(text)
}

#[cfg(test)]
mod tests {
    #[test]
    fn code_page_437_has_one_character_for_each_high_byte() {
        let text = super::cp437(b"a\x7F\x80\x9B\xE1\xFF").expect("the text fits");
        assert_eq!(text, "a\u{7F}Ç¢ß\u{A0}");
    }
}
