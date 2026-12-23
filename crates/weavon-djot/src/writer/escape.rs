use weavon_core::shared::{str_from, str_range};

use super::Render;
use super::out::Held;

/// What is around a text.
#[derive(Clone, Copy)]
pub(super) struct Place {
    pub(super) after_markup: bool,
    pub(super) trailing_dollar: bool,
    pub(super) line_start: bool,
    pub(super) after_space: bool,
}

impl Render<'_> {
    /// Escapes text for Djot. A space that starts a line gets an empty `{}`
    /// before it, as Pandoc writes, so that the line keeps its leading space.
    ///
    /// Each lone space becomes a breakable space, so that a line can wrap
    /// there, as Pandoc does.
    pub(super) fn escape(&mut self, text: &str, place: Place) {
        let bytes = text.as_bytes();
        let mut after_space = place.after_space;
        let mut after_bracket = place.after_markup;
        let mut at_line_start = place.line_start;
        // The text from `start` to `at` waits. `self.word` goes before it.
        let mut start = 0;
        let mut at = 0;
        while let Some(&byte) = bytes.get(at) {
            if is_plain(byte) {
                (after_space, after_bracket, at_line_start) = (false, false, false);
                at += 1;
                continue;
            }
            let line_space = std::mem::replace(&mut at_line_start, byte == b'\n') && byte == b' ';
            let lone = byte == b' ' && !after_space;
            after_space = byte == b' ';
            let bracket_before = std::mem::replace(&mut after_bracket, byte == b']');
            let next = bytes.get(at + 1).copied();
            let (length, new) = match byte {
                b' ' if line_space => (0, "{}"),
                b'\\' | b'`' | b'*' | b'_' | b'^' | b'~' | b'[' | b']' | b'{' | b'}' | b'<'
                | b'>' | b'|' | b'\'' | b'"' => (0, "\\"),
                b'!' if next == Some(b'[') || text == "!" => (0, "\\"),
                b'$' if next == Some(b'`') || place.trailing_dollar && next.is_none() => (0, "\\"),
                b'-' if next == Some(b'-') => (0, "\\"),
                b'.' if next == Some(b'.') && bytes.get(at + 2) == Some(&b'.') => (0, "\\"),
                b':' if bracket_before
                    || str_from(text, at + 1)
                        .chars()
                        .next()
                        .is_some_and(|c| !c.is_whitespace()) =>
                {
                    (0, "\\")
                }
                0xe2 => match bytes.get(at + 1..at + 3) {
                    Some([0x80, 0xa6]) => (3, "..."),
                    Some([0x80, 0x93]) => (3, "--"),
                    Some([0x80, 0x94]) => (3, "---"),
                    Some([0x80, 0x99]) => (3, "'"),
                    Some([0x80, 0x9c]) => (3, "\""),
                    _ => (0, ""),
                },
                _ => (0, ""),
            };
            if !new.is_empty() {
                self.word.push_str(str_range(text, start, at));
                self.word.push_str(new);
                start = at + length;
            }
            if lone {
                self.word_end(str_range(text, start, at));
                self.out.put(Held::Space);
                start = at + 1;
            }
            at += length.max(1);
        }
        self.word_end(str_from(text, start));
    }

    fn word_end(&mut self, rest: &str) {
        if self.word.is_empty() {
            self.out.text(rest);
        } else {
            self.word.push_str(rest);
            self.out.text(&self.word);
            self.word.clear();
        }
    }
}

/// Tells whether `byte` always stays as it is.
const fn is_plain(byte: u8) -> bool {
    const SPECIAL: &[u8] = b" \n\\`*_^~[]{}<>|'\"!$-.:\xe2";
    const PLAIN: [bool; 256] = {
        let mut plain = [true; 256];
        let mut index = 0;
        while index < SPECIAL.len() {
            plain[SPECIAL[index] as usize] = false;
            index += 1;
        }
        plain
    };
    PLAIN[byte as usize]
}
