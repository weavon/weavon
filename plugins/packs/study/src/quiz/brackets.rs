//! The brackets that are open at a place of a YAML text.
//!
//! In braces, a list or a map between two commas is a key. In square brackets it is a value.
//! Only a quoted text or a comment can have a bracket with another function there.

use weavon_plugin_kit::text::find_byte;

/// The open brackets.
#[derive(Default)]
pub(super) struct Brackets {
    /// A quoted text or a comment has a bracket, so the count of the brackets can be wrong.
    are_in_texts: bool,
    ignores_texts: bool,
    is_single: bool,
    is_double: bool,
    is_comment: bool,
    /// One bit for each open bracket, which is 1 for a brace. The lowest bit is for the last
    /// bracket. The parser permits fewer open brackets than this number has bits.
    open: u64,
    open_in_line: usize,
}

impl Brackets {
    /// The brackets of a text that has some of them in quoted texts or in comments.
    pub(super) fn in_texts(text: &str) -> Brackets {
        Brackets {
            // Without a brace, no comma ends a key.
            are_in_texts: find_byte(text.as_bytes(), b'{').is_some(),
            ignores_texts: true,
            ..Brackets::default()
        }
    }

    /// Tells whether the count can be wrong, and [`Brackets::in_texts`] is necessary.
    pub(super) fn are_unknown(&self) -> bool {
        self.are_in_texts && !self.ignores_texts
    }

    pub(super) fn are_certain(&self) -> bool {
        !self.are_in_texts
    }

    /// Looks for the quoted texts and the comments with `byte`, which is a mark at `at`. Each
    /// quote after a space or a mark counts as the start of a quoted text.
    pub(super) fn add_mark(&mut self, text: &[u8], at: usize, byte: u8) {
        let before = || {
            let before = at.checked_sub(1).and_then(|before| text.get(before));
            before.copied().unwrap_or(b'\n')
        };
        let is_start = |before: u8| before.is_ascii_whitespace() || b",[]{}:".contains(&before);
        match byte {
            b'"' => self.is_double = is_start(before()) || self.is_double && before() == b'\\',
            b'\'' => {
                let is_pair = before() == b'\'' || text.get(at + 1) == Some(&b'\'');
                self.is_single = is_start(before()) || self.is_single && is_pair;
            }
            b'#' => self.is_comment |= is_start(before()),
            b'\n' | b'\r' => {
                self.is_comment = false;
                self.open_in_line = 0;
            }
            b'[' | b']' | b'{' | b'}' if !self.ignores_texts => {
                self.are_in_texts |= self.is_single || self.is_double || self.is_comment;
            }
            _ => {}
        }
    }

    pub(super) fn open(&mut self, is_brace: bool) {
        self.open = self.open << 1 | u64::from(is_brace);
        self.open_in_line += 1;
    }

    /// Closes the last bracket, and tells whether the current line has its start.
    pub(super) fn close(&mut self) -> bool {
        self.open >>= 1;
        let starts_in_line = self.open_in_line > 0;
        self.open_in_line = self.open_in_line.saturating_sub(1);
        starts_in_line
    }

    /// Tells whether the last open bracket is a brace.
    pub(super) fn has_brace(&self) -> bool {
        self.open & 1 == 1
    }
}
