use std::borrow::Cow;
use weavon_ast::slicing::SliceExt as _;

use super::page::Page;

/// What the first inline of a list follows. Pandoc escapes a list marker at
/// the start of a line, and also after `Mark`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Start {
    /// The opening of `#emph[` or another mark. Pandoc escapes a list marker
    /// and `(`.
    Mark,
    /// Other markup or a new line. Pandoc escapes `(`.
    Markup,
    LineBlockBreak,
}

impl Start {
    /// The start of the inlines of a span or a citation that writes no markup
    /// of its own.
    pub(super) fn through(start: Option<Self>) -> Self {
        match start {
            Some(Self::Mark) => Self::Mark,
            _ => Self::Markup,
        }
    }
}

const PLAIN: u8 = 0;
/// A character that some text needs an escape for.
const SPECIAL: u8 = 1;
/// A character that is not printable ASCII.
const WIDE: u8 = 2;

static CLASSES: [u8; 256] = {
    let mut classes = [WIDE; 256];
    let mut byte = 0;
    while byte < 0x80 {
        classes[byte as usize] = match byte {
            b'"' | b'#' | b'$' | b'\'' | b'*' | b'-'..=b'/' | b'<' | b'>'..=b'@' => SPECIAL,
            b'['..=b']' | b'_' | b'`' | b'~' => SPECIAL,
            b' '..=b'~' => PLAIN,
            _ => WIDE,
        };
        byte += 1;
    }
    classes
};

fn class(byte: u8) -> u8 {
    CLASSES.copy_at(usize::from(byte))
}

pub(super) fn markup(out: &mut Page, text: &str, smart: bool, start: Option<Start>) {
    let Some(&head) = text.as_bytes().first() else {
        return;
    };
    let classes = text.bytes().fold(PLAIN, |all, byte| all | class(byte));
    let escaped = if classes == PLAIN {
        Cow::Borrowed(text)
    } else {
        escape(text, smart)
    };
    let marker = match head {
        b'+' | b'-' | b'/' | b'=' => true,
        b'0'..=b'9' => {
            let rest = text.trim_start_matches(|c: char| c.is_ascii_digit());
            rest == "." || rest.starts_with(". ")
        }
        _ => false,
    };
    if head == b';'
        || start == Some(Start::Mark) && marker
        || head == b'(' && matches!(start, Some(Start::Mark | Start::Markup))
    {
        out.parts(&["\\", &escaped]);
        return;
    }
    if marker {
        out.after_break("\\");
    }
    if classes & WIDE == 0 {
        out.ascii(&escaped);
    } else {
        out.text(&escaped);
    }
}

fn escape(text: &str, smart: bool) -> Cow<'_, str> {
    let mut out = String::new();
    let mut plain = 0;
    let mut previous = 0;
    for (index, &byte) in text.as_bytes().iter().enumerate() {
        let backslash = match byte {
            b'"' | b'\'' => smart,
            b'-' => smart && previous == b'-',
            b'.' => smart && previous == b'.' || index == 0 && text.len() > 1,
            b'/' => previous == b'/',
            b'?' => smart && previous == b'-',
            0..0x80 => class(byte) == SPECIAL,
            _ => {
                let rest = text.as_bytes().get(index..).unwrap_or_default();
                let (len, replacement) = match rest {
                    [0xc2, 0xa0, ..] => (2, "~"),
                    [0xe2, 0x80, 0x99, ..] if smart => (3, "'"),
                    [0xe2, 0x80, 0x93, ..] if smart => (3, "--"),
                    [0xe2, 0x80, 0x94, ..] if smart => (3, "---"),
                    _ => (0, ""),
                };
                if len > 0 {
                    out.push_str(text.at(plain..index));
                    out.push_str(replacement);
                    plain = index + len;
                }
                false
            }
        };
        if backslash {
            out.push_str(text.at(plain..index));
            out.push('\\');
            plain = index;
        }
        previous = byte;
    }
    if plain == 0 && out.is_empty() {
        return Cow::Borrowed(text);
    }
    out.push_str(text.at(plain..));
    Cow::Owned(out)
}
