use super::Decoder;
use crate::json::swar::{find_special, starts_with_16};
use crate::{Citation, CitationMode, Inline, MathType, QuoteType, Text};

const T: u64 = b't' as u64;
const P: u64 = b'p' as u64;
const O: u64 = b'o' as u64;

/// The parts of `{"t":"Str","c":"`, `{"t":"Space"}` and `{"t":"SoftBreak"}`
/// as words of 8 bytes. The last byte of the first word tells them apart.
const TAG_S: u64 = u64::from_le_bytes(*b"{\"t\":\"S\0");
const STR_END: u64 = u64::from_le_bytes(*b"r\",\"c\":\"");
const SPACE_END: u64 = u64::from_le_bytes(*b"\0\0\0ace\"}");
const SOFT_BREAK_END: u64 = u64::from_le_bytes(*b"ftBreak\"");

const END_AND_SPACE: &[u8; 16] = br#""},{"t":"Space"}"#;

impl<'a> Decoder<'a> {
    pub(super) fn inlines(&mut self, out: &mut Vec<Inline>) -> Option<()> {
        *out = self.inline_list()?;
        Some(())
    }

    pub(super) fn inline_list(&mut self) -> Option<Vec<Inline>> {
        if !self.start()? {
            return Some(Vec::new());
        }
        let base = self.inlines.len();
        let text = self.text;
        let leaf_fits = self.depth < self.limit;
        let mut pos = self.pos;
        loop {
            let end = if leaf_fits {
                self.leaf(text, pos)
            } else {
                None
            };
            pos = match end {
                Some(end) => end,
                None => {
                    self.pos = pos;
                    self.inline()?;
                    self.pos
                }
            };
            if text.as_bytes().get(pos) == Some(&b',') {
                pos += 1;
                continue;
            }
            self.pos = pos;
            if !self.more(b']')? {
                break;
            }
            pos = self.pos;
        }
        Some(self.inlines.split_off(base))
    }

    /// Reads a word without escapes, a space, a word and a space, or a soft break
    /// in compact form at `pos`, and returns the position after it.
    #[inline(always)]
    fn leaf(&mut self, text: &'a str, pos: usize) -> Option<usize> {
        let bytes = text.as_bytes();
        let (first, rest) = bytes.get(pos..)?.split_first_chunk::<8>()?;
        let (second, _) = rest.split_first_chunk::<8>()?;
        let second = u64::from_le_bytes(*second);
        let tag = (u64::from_le_bytes(*first) ^ TAG_S).rotate_left(8);
        if tag == T && second == STR_END {
            let start = pos + 16;
            let end = find_special(bytes, start)?;
            let before_space = starts_with_16(&bytes[end..], END_AND_SPACE);
            if !before_space && bytes.get(end..end + 2) != Some(b"\"}") {
                return self.escaped_word(start);
            }
            let word = Text::new(text.get(start..end)?);
            self.inlines.push(Inline::Str(word));
            if !before_space {
                return Some(end + 2);
            }
            self.inlines.push(Inline::Space);
            Some(end + 16)
        } else if tag == P && second << 24 == SPACE_END {
            self.inlines.push(Inline::Space);
            Some(pos + 13)
        } else if tag == O && second == SOFT_BREAK_END && bytes.get(pos + 16) == Some(&b'}') {
            self.inlines.push(Inline::SoftBreak);
            Some(pos + 17)
        } else {
            None
        }
    }

    #[cold]
    #[inline(never)]
    fn escaped_word(&mut self, start: usize) -> Option<usize> {
        self.pos = start;
        let word = self.escaped()?;
        self.byte(b'}')?;
        self.inlines.push(Inline::Str(word));
        Some(self.pos)
    }

    /// Reads an inline and puts it on the stack.
    #[inline(never)]
    fn inline(&mut self) -> Option<()> {
        let name = self.tag()?;
        let content = self.has_content()?;
        let mut inline = match name {
            "Str" => Inline::Str(Text::default()),
            "Emph" => Inline::Emph(Vec::new()),
            "Underline" => Inline::Underline(Vec::new()),
            "Strong" => Inline::Strong(Vec::new()),
            "Strikeout" => Inline::Strikeout(Vec::new()),
            "Superscript" => Inline::Superscript(Vec::new()),
            "Subscript" => Inline::Subscript(Vec::new()),
            "SmallCaps" => Inline::SmallCaps(Vec::new()),
            "Quoted" => Inline::Quoted(QuoteType::SingleQuote, Vec::new()),
            "Cite" => Inline::Cite(Box::default()),
            "Code" => Inline::Code(Box::default()),
            "Space" => Inline::Space,
            "SoftBreak" => Inline::SoftBreak,
            "LineBreak" => Inline::LineBreak,
            "Math" => Inline::Math(MathType::DisplayMath, Text::default()),
            "RawInline" => Inline::RawInline(Box::default()),
            "Link" => Inline::Link(Box::default()),
            "Image" => Inline::Image(Box::default()),
            "Note" => Inline::Note(Vec::new()),
            "Span" => Inline::Span(Box::default()),
            _ => return None,
        };
        let is_leaf = matches!(
            inline,
            Inline::Space | Inline::SoftBreak | Inline::LineBreak
        );
        if content == is_leaf {
            return None;
        }
        match &mut inline {
            Inline::Str(text) => self.text(text)?,
            Inline::Emph(inlines)
            | Inline::Underline(inlines)
            | Inline::Strong(inlines)
            | Inline::Strikeout(inlines)
            | Inline::Superscript(inlines)
            | Inline::Subscript(inlines)
            | Inline::SmallCaps(inlines) => self.inlines(inlines)?,
            Inline::Quoted(kind, inlines) => {
                self.open(b'[')?;
                *kind = match self.bare()? {
                    "SingleQuote" => QuoteType::SingleQuote,
                    "DoubleQuote" => QuoteType::DoubleQuote,
                    _ => return None,
                };
                self.comma()?;
                self.inlines(inlines)?;
                self.close(b']')?;
            }
            Inline::Cite(cite) => {
                self.open(b'[')?;
                self.items(&mut |decoder| decoder.citation(&mut cite.0))?;
                self.comma()?;
                self.inlines(&mut cite.1)?;
                self.close(b']')?;
            }
            Inline::Code(code) => self.attr_text(code)?,
            Inline::Math(kind, text) => {
                self.open(b'[')?;
                *kind = match self.bare()? {
                    "DisplayMath" => MathType::DisplayMath,
                    "InlineMath" => MathType::InlineMath,
                    _ => return None,
                };
                self.comma()?;
                self.text(text)?;
                self.close(b']')?;
            }
            Inline::RawInline(raw) => self.texts(&mut raw.0.0, &mut raw.1)?,
            Inline::Link(link) | Inline::Image(link) => self.link(link)?,
            Inline::Note(blocks) => self.blocks(blocks)?,
            Inline::Span(span) => self.attr_inlines(span)?,
            Inline::Space | Inline::SoftBreak | Inline::LineBreak => {}
        }
        if content {
            self.end()?;
        }
        self.inlines.push(inline);
        Some(())
    }

    /// Reads a record `Citation` with its keys in the order of Pandoc.
    fn citation(&mut self, out: &mut Vec<Citation>) -> Option<()> {
        out.push(Citation {
            id: Text::default(),
            prefix: Vec::new(),
            suffix: Vec::new(),
            mode: CitationMode::NormalCitation,
            note_num: 0,
            hash: 0,
        });
        let citation = out.last_mut()?;
        self.open(b'{')?;
        self.field(br#""citationId":"#)?;
        self.text(&mut citation.id)?;
        self.comma()?;
        self.field(br#""citationPrefix":"#)?;
        self.inlines(&mut citation.prefix)?;
        self.comma()?;
        self.field(br#""citationSuffix":"#)?;
        self.inlines(&mut citation.suffix)?;
        self.comma()?;
        self.field(br#""citationMode":"#)?;
        citation.mode = match self.bare()? {
            "AuthorInText" => CitationMode::AuthorInText,
            "SuppressAuthor" => CitationMode::SuppressAuthor,
            "NormalCitation" => CitationMode::NormalCitation,
            _ => return None,
        };
        self.comma()?;
        self.field(br#""citationNoteNum":"#)?;
        self.int(&mut citation.note_num)?;
        self.comma()?;
        self.field(br#""citationHash":"#)?;
        self.int(&mut citation.hash)?;
        self.end()
    }

    /// Reads `text`, a quoted key and its `:`, with or without white space.
    fn field(&mut self, text: &[u8]) -> Option<()> {
        if self.eat(text) {
            return Some(());
        }
        let key = self.key()?;
        text.get(1..=key.len())
            .is_some_and(|name| name == key.as_bytes() && text.len() == key.len() + 3)
            .then_some(())
    }
}
