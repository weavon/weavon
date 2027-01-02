use std::hash::BuildHasherDefault;

use weavon_ast::{Inline, Text};

use super::fx_hash::FxHasher;
use super::identifiers::UsedIds;
use super::text::is_html_break;
use crate::{Extension, Extensions};

/// An [`IdentifierSet`](super::IdentifierSet) with [`FxHasher`].
#[derive(Default)]
pub struct FastIdentifierSet {
    ids: UsedIds<BuildHasherDefault<FxHasher>>,
}

impl FastIdentifierSet {
    /// Tells whether the set holds no identifier.
    pub fn is_empty(&self) -> bool {
        self.ids.used.is_empty()
    }

    /// Reserves space for `additional` more identifiers.
    pub fn reserve(&mut self, additional: usize) {
        self.ids.used.reserve(additional);
    }

    /// See [`IdentifierSet::register`](super::IdentifierSet::register).
    pub fn register(&mut self, id: &str) -> bool {
        self.ids.register(id)
    }

    /// See [`IdentifierSet::unique`](super::IdentifierSet::unique).
    pub fn unique(&mut self, base: &str) -> Text {
        self.ids.unique(base)
    }
}

struct AsciiId<'a> {
    out: &'a mut String,
    gfm: bool,
    check_emoji_span: bool,
    in_word: bool,
    pending_dash: bool,
    seen_letter: bool,
}

impl AsciiId<'_> {
    #[inline(always)]
    fn push_byte(&mut self, b: u8) {
        self.out.push(char::from(b));
    }

    #[inline]
    fn push_space(&mut self) {
        if self.gfm {
            self.push_byte(b'-');
        } else if self.in_word {
            self.in_word = false;
            self.pending_dash = true;
        }
    }

    #[inline]
    #[cfg_attr(weavon_dist, optimize(speed))]
    fn start_word(&mut self) {
        if !self.in_word {
            if self.pending_dash && self.seen_letter {
                self.push_byte(b'-');
            }
            self.pending_dash = false;
            self.in_word = true;
        }
    }

    #[inline]
    #[cfg_attr(weavon_dist, optimize(speed))]
    fn push_str(&mut self, s: &str) -> bool {
        let bytes = s.as_bytes();
        if self.gfm {
            for &b in bytes {
                if b >= 0x80 {
                    return false;
                }
                match b {
                    b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' => self.push_byte(b),
                    b'A'..=b'Z' => self.push_byte(b | 0x20),
                    b' ' | b'\t'..=b'\r' => self.push_byte(b'-'),
                    _ => {}
                }
            }
        } else {
            for &b in bytes {
                if b >= 0x80 {
                    return false;
                }
                match b {
                    b'a'..=b'z' => {
                        self.start_word();
                        self.seen_letter = true;
                        self.push_byte(b);
                    }
                    b'A'..=b'Z' => {
                        self.start_word();
                        self.seen_letter = true;
                        self.push_byte(b | 0x20);
                    }
                    b'0'..=b'9' | b'_' | b'-' | b'.' => {
                        self.start_word();
                        if self.seen_letter {
                            self.push_byte(b);
                        }
                    }
                    b' ' | b'\t'..=b'\r' => self.push_space(),
                    _ => {}
                }
            }
        }
        true
    }

    #[inline]
    #[cfg_attr(weavon_dist, optimize(speed))]
    fn feed(&mut self, inlines: &[Inline], depth: usize) -> bool {
        if depth >= 16 {
            return false;
        }
        for inline in inlines {
            match inline {
                Inline::Str(text) | Inline::Math(_, text) => {
                    if !self.push_str(text) {
                        return false;
                    }
                }
                Inline::Code(b) => {
                    if !self.push_str(&b.1) {
                        return false;
                    }
                }
                Inline::Space | Inline::SoftBreak | Inline::LineBreak => self.push_space(),
                Inline::RawInline(b) if is_html_break(b) => {
                    self.push_space();
                }
                Inline::RawInline(..) | Inline::Note(_) => {}
                Inline::Span(b) => {
                    let (attr, content) = &**b;
                    if self.check_emoji_span
                        && attr.id.is_empty()
                        && attr.classes.len() == 1
                        && attr.classes[0] == "emoji"
                        && attr.attributes.len() == 1
                        && attr.attributes[0].0 == "data-emoji"
                    {
                        return false;
                    }
                    if !self.feed(content, depth + 1) {
                        return false;
                    }
                }
                Inline::Quoted(_, content)
                | Inline::Emph(content)
                | Inline::Underline(content)
                | Inline::Strong(content)
                | Inline::Strikeout(content)
                | Inline::Superscript(content)
                | Inline::Subscript(content)
                | Inline::SmallCaps(content) => {
                    if !self.feed(content, depth + 1) {
                        return false;
                    }
                }
                Inline::Cite(b) => {
                    if !self.feed(&b.1, depth + 1) {
                        return false;
                    }
                }
                Inline::Link(b) | Inline::Image(b) => {
                    if !self.feed(&b.1, depth + 1) {
                        return false;
                    }
                }
            }
        }
        true
    }
}

/// Writes the automatic identifier of a heading to `out` with the rules of
/// [`auto_identifier`](super::auto_identifier), when the heading text is
/// ASCII. Returns `false` when the text has a character outside ASCII, an
/// emoji span when `gfm_auto_identifiers` or `ascii_identifiers` is on, or
/// 16 or more levels of nested inlines. The caller then uses
/// `auto_identifier`.
#[inline]
pub fn ascii_auto_identifier_into(inlines: &[Inline], exts: Extensions, out: &mut String) -> bool {
    out.clear();
    let gfm = exts.contains(Extension::GfmAutoIdentifiers);
    let check_emoji_span = gfm || exts.contains(Extension::AsciiIdentifiers);
    let mut state = AsciiId {
        out,
        gfm,
        check_emoji_span,
        in_word: false,
        pending_dash: false,
        seen_letter: false,
    };
    if !state.feed(inlines, 0) {
        state.out.clear();
        return false;
    }
    if !state.gfm && !state.seen_letter {
        state.out.clear();
    }
    true
}
