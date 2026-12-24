use weavon_core::shared::{str_from, str_range};

use super::Render;
use super::out::Held;

#[derive(Clone, Copy)]
pub(super) struct TextContext {
    pub(super) after_markup: bool,
    pub(super) trailing_dollar: bool,
    pub(super) line_start: bool,
    pub(super) after_space: bool,
}

impl Render<'_> {
    /// Pandoc writes an empty `{}` before a space that starts a line. It can
    /// break a line at the first space of a run, but not at the other spaces.
    pub(super) fn escape(&mut self, text: &str, around: TextContext) {
        let bytes = text.as_bytes();
        let mut after_space = around.after_space;
        let mut after_bracket = around.after_markup;
        let mut at_line_start = around.line_start;
        let mut pending_start = 0;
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
                b'$' if next == Some(b'`') || around.trailing_dollar && next.is_none() => (0, "\\"),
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
                self.escaped_word
                    .push_str(str_range(text, pending_start, at));
                self.escaped_word.push_str(new);
                pending_start = at + length;
            }
            if lone {
                self.word_end(str_range(text, pending_start, at));
                self.out.put(Held::Space);
                pending_start = at + 1;
            }
            at += length.max(1);
        }
        self.word_end(str_from(text, pending_start));
    }

    fn word_end(&mut self, rest: &str) {
        if self.escaped_word.is_empty() {
            self.out.text(rest);
        } else {
            self.escaped_word.push_str(rest);
            self.out.text(&self.escaped_word);
            self.escaped_word.clear();
        }
    }
}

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
