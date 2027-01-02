/// Each glyph and its groff name.
const GLYPHS: &str = include_str!("../../data/glyphs.txt");

/// Returns the character that [`escape_glyph`] writes with `name`.
pub(crate) fn glyph_from_name(name: &str) -> Option<char> {
    GLYPHS.lines().find_map(|row| {
        let mut chars = row.chars();
        let glyph = chars.next()?;
        (chars.as_str() == name).then_some(glyph)
    })
}

/// Writes the groff escape of a character outside ASCII.
pub(super) fn escape_glyph(ch: char, out: &mut String) {
    let name = GLYPHS.lines().find_map(|row| row.strip_prefix(ch));
    if let Some(name) = name.filter(|name| name.len() == 2) {
        out.push_str("\\(");
        out.push_str(name);
        return;
    }
    out.push_str("\\C'");
    match name {
        Some(name) => out.push_str(name),
        None => {
            out.push('u');
            weavon_data::push_hex(out, u64::from(u32::from(ch)), 4, true);
        }
    }
    out.push('\'');
}
