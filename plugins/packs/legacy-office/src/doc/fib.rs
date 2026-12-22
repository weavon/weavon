use weavon_plugin_sdk::Failure;

use crate::bytes::{index, slice, u16_at, u32_at};

const IDENT: u16 = 0xA5EC;
/// The first version of the format that MS-DOC describes, Word 97.
const WORD_97: u16 = 0x00C1;
const FLAGS: usize = 0x0A;
const STORY_LENGTHS: usize = 0x4C;
const PAIR_COUNT: usize = 0x98;
const PAIRS: usize = 0x9A;

/// The numbers of the `FibRgFcLcb97` fields that the reader uses. Each field
/// has the offset and the size of a structure in the table stream.
#[derive(Debug, Clone, Copy)]
pub(super) enum Part {
    StyleSheet = 1,
    FootnoteRefs = 2,
    FootnoteTexts = 3,
    CharacterPages = 12,
    ParagraphPages = 13,
    Fonts = 15,
    Fields = 16,
    FootnoteFields = 18,
    BookmarkNames = 21,
    BookmarkStarts = 22,
    Pieces = 33,
    Shapes = 40,
    EndnoteRefs = 46,
    EndnoteTexts = 47,
    EndnoteFields = 48,
    TextBoxes = 56,
    TextBoxFields = 57,
    Lists = 73,
    ListOverrides = 74,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Span {
    pub(super) start: u32,
    pub(super) end: u32,
}

impl Span {
    pub(super) fn place(self, start: u32, end: u32) -> Self {
        let at = |position: u32| self.start.saturating_add(position).min(self.end);
        Span {
            start: at(start),
            end: at(end),
        }
    }
}

/// The file information block at the start of the `WordDocument` stream.
pub(super) struct Fib<'a> {
    stream: &'a [u8],
    pair_count: usize,
    pub(super) main: Span,
    pub(super) footnotes: Span,
    pub(super) endnotes: Span,
    pub(super) text_boxes: Span,
}

impl<'a> Fib<'a> {
    pub(super) fn read(stream: &'a [u8]) -> Result<Self, Failure> {
        const ENCRYPTED: u16 = 0x0100;
        let ident = u16_at(stream, 0).ok_or(Failure::Malformed)?;
        let version = u16_at(stream, 2).ok_or(Failure::Malformed)?;
        if ident != IDENT || version < WORD_97 {
            return Err(Failure::UnknownFormat);
        }
        let flags = u16_at(stream, FLAGS).ok_or(Failure::Malformed)?;
        if flags & ENCRYPTED != 0 {
            return Err(Failure::Encrypted);
        }
        const RESERVED: usize = 3;
        let mut end = 0_u32;
        let mut stories = [Span::default(); 8];
        for (number, story) in stories.iter_mut().enumerate() {
            let start = end;
            if number != RESERVED {
                let len = u32_at(stream, STORY_LENGTHS + number * 4).ok_or(Failure::Malformed)?;
                end = end.checked_add(len).ok_or(Failure::Malformed)?;
            }
            *story = Span { start, end };
        }
        let [main, footnotes, _, _, _, endnotes, text_boxes, _] = stories;
        Ok(Fib {
            stream,
            pair_count: u16_at(stream, PAIR_COUNT).ok_or(Failure::Malformed)?.into(),
            main,
            footnotes,
            endnotes,
            text_boxes,
        })
    }

    pub(super) fn table_stream(&self) -> &'static str {
        const SECOND_TABLE: u16 = 0x0200;
        match u16_at(self.stream, FLAGS) {
            Some(flags) if flags & SECOND_TABLE != 0 => "1Table",
            _ => "0Table",
        }
    }

    pub(super) fn place(&self, part: Part) -> Option<(usize, usize)> {
        let number = part as usize;
        let pair = PAIRS + number * 8;
        let is_present = number < self.pair_count;
        let place =
            is_present.then_some((u32_at(self.stream, pair)?, u32_at(self.stream, pair + 4)?));
        place.map(|(at, len)| (index(at), index(len)))
    }

    pub(super) fn part<'t>(&self, table: &'t [u8], part: Part) -> &'t [u8] {
        self.place(part)
            .and_then(|(at, len)| slice(table, at, len))
            .unwrap_or_default()
    }
}
