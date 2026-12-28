//! The fuel to write a block as JSON. Each number is a little above the measured fuel.

use std::ops::RangeInclusive;

use weavon_ast::{Attr, Block, Caption, Inline, Meta, MetaValue, Row, Text};
use weavon_plugin_sdk::Failure;

use crate::work::check_fuel;

/// The units that the count can add between two questions to the host.
const UNASKED_UNITS: u64 = 100_000;

const UNITS_PER_TEXT_BYTE: u64 = 8;
const UNITS_PER_ESCAPE: u64 = 175;
/// The first escape in a text ends the fast copy of the encoder. It then copies groups of
/// bytes, and the bytes after the last group one after the other.
const UNITS_OF_FIRST_ESCAPE: u64 = 300;
const UNITS_PER_SLOW_BYTE: u64 = 6;
const UNITS_PER_LAST_BYTE: u64 = 65;
const MAX_LAST_BYTES: u64 = 7;

/// Counts the bytes of `text` that need an escape in JSON, and each `!`, because the encoder
/// writes a word with this character as slowly as a word with an escape. A byte after such
/// a byte can also be in the count, and a byte near the end can be in it two times. This
/// reads a group of bytes in one step, because the check of each byte uses much more fuel.
pub(super) fn escapes(text: &str) -> u64 {
    const ONES: u64 = u64::MAX / 255;
    const HIGH: u64 = ONES * 0x80;
    let marks = |bytes: [u8; 8]| {
        let bytes = u64::from_le_bytes(bytes);
        // The control characters, the space, `!`, and `"`.
        let low = bytes.wrapping_sub(ONES * u64::from(b'#')) & !bytes;
        let space = bytes ^ (ONES * u64::from(b' '));
        let not_space = ((space & !HIGH) + !HIGH) | space;
        let backslash = bytes ^ (ONES * u64::from(b'\\'));
        let backslash = backslash.wrapping_sub(ONES) & !backslash;
        u64::from(((low & not_space | backslash) & HIGH).count_ones())
    };
    let bytes = text.as_bytes();
    // The last group can have bytes of the group before it, so no byte needs a step.
    if let Some(last) = bytes.last_chunk() {
        let (groups, _) = bytes[..bytes.len() - 1].as_chunks();
        return groups.iter().map(|group| marks(*group)).sum::<u64>() + marks(*last);
    }
    let bytes = bytes.iter();
    let bytes = bytes.filter(|&&byte| byte < b'#' && byte != b' ' || byte == b'\\');
    bytes.count() as u64
}

/// The fuel of the escapes in `text`, above the fuel of a text with no escape.
fn escape_units(text: &str) -> u64 {
    let escapes = escapes(text);
    if escapes == 0 {
        return 0;
    }
    let len = text.len() as u64;
    let last_bytes = MAX_LAST_BYTES.min(len - 1);
    UNITS_OF_FIRST_ESCAPE
        + escapes * UNITS_PER_ESCAPE
        + len * UNITS_PER_SLOW_BYTE
        + last_bytes * UNITS_PER_LAST_BYTE
}

/// The largest fuel of the escapes in `texts` texts that have `bytes` bytes together.
fn largest_escape_units(texts: u64, bytes: u64) -> u64 {
    const UNITS_PER_BYTE: u64 = UNITS_PER_ESCAPE + UNITS_PER_SLOW_BYTE + UNITS_PER_LAST_BYTE;
    texts * UNITS_OF_FIRST_ESCAPE + bytes * UNITS_PER_BYTE
}

/// The fuel to write a value, and how many lists of blocks and inlines are in each other.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Size {
    pub(super) units: u64,
    pub(super) depth: usize,
}

/// The fuel of the parts of one block. The count asks the host as it goes, so it stops
/// at a block that is too large before it reads all of the block.
#[derive(Debug)]
struct Count {
    units: u64,
    ask_at: u64,
    /// Whether the count reads each text. Without this, each byte of a text has the fuel
    /// of an escape.
    is_exact: bool,
    level: usize,
    depth: usize,
}

/// The size of `block`. The release of its memory uses less. Most hosts have the
/// fuel for a block that has only quotes, so this reads the texts only when that count
/// is too large.
///
/// # Errors
///
/// [`Failure::Limit`] when the host does not have the fuel.
pub(super) fn of_block(block: &Block) -> Result<Size, Failure> {
    let size = |is_exact| {
        let mut count = Count::new(is_exact);
        count.block(block)?;
        count.size()
    };
    size(false).or_else(|_| size(true))
}

/// The size of `meta`. The release of its memory uses less.
///
/// # Errors
///
/// [`Failure::Limit`] when the host does not have the fuel.
pub(super) fn of_meta(meta: &Meta) -> Result<Size, Failure> {
    let mut count = Count::new(true);
    for (name, value) in &meta.0 {
        count.text(name)?;
        count.meta(value)?;
    }
    count.size()
}

impl Count {
    fn new(is_exact: bool) -> Self {
        Count {
            units: 0,
            ask_at: UNASKED_UNITS,
            is_exact,
            level: 0,
            depth: 0,
        }
    }

    fn size(&self) -> Result<Size, Failure> {
        let &Count { units, depth, .. } = self;
        check_fuel(units).map(|()| Size { units, depth })
    }

    fn enter(&mut self) {
        self.level += 1;
        self.depth = self.depth.max(self.level);
    }

    fn add(&mut self, units: u64) -> Result<(), Failure> {
        self.units = self.units.saturating_add(units);
        if self.units < self.ask_at {
            return Ok(());
        }
        self.ask_at = self.units.saturating_add(UNASKED_UNITS);
        check_fuel(self.units)
    }

    fn text(&mut self, text: &str) -> Result<(), Failure> {
        let len = text.len() as u64;
        self.add(len * UNITS_PER_TEXT_BYTE)?;
        self.add(match self.is_exact {
            true => escape_units(text),
            false => largest_escape_units(1, len),
        })
    }

    fn texts<'t>(&mut self, texts: impl IntoIterator<Item = &'t Text>) -> Result<(), Failure> {
        const UNITS_PER_TEXT: u64 = 330;
        texts.into_iter().try_for_each(|text| {
            self.add(UNITS_PER_TEXT)?;
            self.text(text)
        })
    }

    fn attr(&mut self, attr: &Attr) -> Result<(), Failure> {
        const UNITS_PER_ATTR: u64 = 550;
        if attr.id.is_empty() && attr.classes.is_empty() && attr.attributes.is_empty() {
            return Ok(());
        }
        self.add(UNITS_PER_ATTR)?;
        if !attr.id.is_empty() {
            self.texts([&attr.id])?;
        }
        self.texts(&attr.classes)?;
        let attributes = attr.attributes.iter();
        self.texts(attributes.flat_map(|(name, value)| [name, value]))
    }

    fn inlines(&mut self, inlines: &[Inline]) -> Result<(), Failure> {
        const UNITS_PER_WORD: u64 = 160;
        const UNITS_PER_SPACE: u64 = 45;
        const UNITS_PER_BREAK: u64 = 80;
        /// The encoder has a quick copy for a word of this length.
        const USUAL_WORD: RangeInclusive<usize> = 1..=24;
        const UNITS_PER_UNUSUAL_WORD: u64 = 180;
        /// To add the units of each word uses more fuel than one sum of a group.
        const GROUP: usize = 128;
        const LONG_WORD: usize = 1 << 10;
        let is_exact = self.is_exact;
        self.enter();
        for group in inlines.chunks(GROUP) {
            let (mut words, mut bytes, mut breaks, mut units) = (0, 0, 0, 0);
            for inline in group {
                match inline {
                    Inline::Str(text) if is_exact && text.len() > LONG_WORD => {
                        self.add(UNITS_PER_WORD)?;
                        self.text(text)?;
                    }
                    Inline::Str(text) => {
                        words += 1;
                        bytes += text.len() as u64;
                        if is_exact {
                            units += escape_units(text);
                            if !USUAL_WORD.contains(&text.len()) {
                                units += UNITS_PER_UNUSUAL_WORD;
                            }
                        }
                    }
                    Inline::Space | Inline::SoftBreak => {}
                    Inline::LineBreak => breaks += 1,
                    inline => self.inline(inline)?,
                }
            }
            if !is_exact {
                units = largest_escape_units(words, bytes);
            }
            units += words * UNITS_PER_WORD + bytes * UNITS_PER_TEXT_BYTE;
            units += breaks * UNITS_PER_BREAK;
            self.add(units + group.len() as u64 * UNITS_PER_SPACE)?;
        }
        self.level -= 1;
        Ok(())
    }

    /// Counts an inline that is not a word or a space.
    fn inline(&mut self, inline: &Inline) -> Result<(), Failure> {
        const UNITS_PER_WRAPPER: u64 = 480;
        const UNITS_PER_CODE: u64 = 370;
        const UNITS_PER_MATH: u64 = 460;
        const UNITS_PER_RAW: u64 = 740;
        const UNITS_PER_LINK: u64 = 2_100;
        const UNITS_PER_CITE: u64 = 1_100;
        const UNITS_PER_CITATION: u64 = 3_000;
        match inline {
            Inline::Str(_) | Inline::Space | Inline::SoftBreak | Inline::LineBreak => Ok(()),
            Inline::Emph(inlines)
            | Inline::Underline(inlines)
            | Inline::Strong(inlines)
            | Inline::Strikeout(inlines)
            | Inline::Superscript(inlines)
            | Inline::Subscript(inlines)
            | Inline::SmallCaps(inlines)
            | Inline::Quoted(_, inlines) => {
                self.add(UNITS_PER_WRAPPER)?;
                self.inlines(inlines)
            }
            Inline::Cite(cite) => {
                self.add(UNITS_PER_CITE)?;
                for citation in &cite.0 {
                    self.add(UNITS_PER_CITATION)?;
                    self.text(&citation.id)?;
                    self.inlines(&citation.prefix)?;
                    self.inlines(&citation.suffix)?;
                }
                self.inlines(&cite.1)
            }
            Inline::Code(code) => {
                self.add(UNITS_PER_CODE)?;
                self.attr(&code.0)?;
                self.text(&code.1)
            }
            Inline::Math(_, text) => {
                self.add(UNITS_PER_MATH)?;
                self.text(text)
            }
            Inline::RawInline(raw) => {
                self.add(UNITS_PER_RAW)?;
                self.text(raw.0.as_str())?;
                self.text(&raw.1)
            }
            Inline::Link(link) | Inline::Image(link) => {
                self.add(UNITS_PER_LINK)?;
                self.attr(&link.0)?;
                self.inlines(&link.1)?;
                self.text(&link.2.url)?;
                self.text(&link.2.title)
            }
            Inline::Note(blocks) => {
                self.add(UNITS_PER_WRAPPER)?;
                self.blocks(blocks)
            }
            Inline::Span(span) => {
                self.add(UNITS_PER_WRAPPER)?;
                self.attr(&span.0)?;
                self.inlines(&span.1)
            }
        }
    }

    fn blocks(&mut self, blocks: &[Block]) -> Result<(), Failure> {
        self.enter();
        for block in blocks {
            self.block(block)?;
        }
        self.level -= 1;
        Ok(())
    }

    fn items(&mut self, items: &[Vec<Block>]) -> Result<(), Failure> {
        const UNITS_PER_ITEM: u64 = 225;
        items.iter().try_for_each(|item| {
            self.add(UNITS_PER_ITEM)?;
            self.blocks(item)
        })
    }

    fn block(&mut self, block: &Block) -> Result<(), Failure> {
        const UNITS_PER_BLOCK: u64 = 350;
        const UNITS_PER_CODE_BLOCK: u64 = 100;
        const UNITS_PER_RAW_BLOCK: u64 = 60;
        const UNITS_PER_ORDERED_LIST: u64 = 120;
        const UNITS_PER_LINE: u64 = 530;
        const UNITS_PER_DEFINITION: u64 = 1_100;
        const UNITS_PER_HEADER: u64 = 230;
        const UNITS_PER_TABLE: u64 = 900;
        const UNITS_PER_FIGURE: u64 = 1_750;
        self.add(UNITS_PER_BLOCK)?;
        match block {
            Block::Plain(inlines) | Block::Para(inlines) => self.inlines(inlines),
            Block::LineBlock(lines) => lines.iter().try_for_each(|line| {
                self.add(UNITS_PER_LINE)?;
                self.inlines(line)
            }),
            Block::CodeBlock(code) => {
                self.add(UNITS_PER_CODE_BLOCK)?;
                self.attr(&code.0)?;
                self.text(&code.1)
            }
            Block::RawBlock(raw) => {
                self.add(UNITS_PER_RAW_BLOCK)?;
                self.text(raw.0.as_str())?;
                self.text(&raw.1)
            }
            Block::BlockQuote(blocks) => self.blocks(blocks),
            Block::OrderedList(list) => {
                self.add(UNITS_PER_ORDERED_LIST)?;
                self.items(&list.1)
            }
            Block::BulletList(items) => self.items(items),
            Block::DefinitionList(entries) => entries.iter().try_for_each(|(term, items)| {
                self.add(UNITS_PER_DEFINITION)?;
                self.inlines(term)?;
                self.items(items)
            }),
            Block::Header(header) => {
                self.add(UNITS_PER_HEADER)?;
                self.attr(&header.1)?;
                self.inlines(&header.2)
            }
            Block::HorizontalRule => Ok(()),
            Block::Table(table) => {
                self.add(UNITS_PER_TABLE + UNITS_PER_BLOCK * table.col_specs.len() as u64)?;
                self.attr(&table.attr)?;
                self.caption(&table.caption)?;
                self.attr(&table.head.attr)?;
                self.rows(&table.head.rows)?;
                for body in &table.bodies {
                    self.add(UNITS_PER_BLOCK)?;
                    self.attr(&body.attr)?;
                    self.rows(&body.head)?;
                    self.rows(&body.body)?;
                }
                self.attr(&table.foot.attr)?;
                self.rows(&table.foot.rows)
            }
            Block::Figure(figure) => {
                self.add(UNITS_PER_FIGURE)?;
                self.attr(&figure.0)?;
                self.caption(&figure.1)?;
                self.blocks(&figure.2)
            }
            Block::Div(div) => {
                self.attr(&div.0)?;
                self.blocks(&div.1)
            }
        }
    }

    fn caption(&mut self, caption: &Caption) -> Result<(), Failure> {
        self.inlines(caption.short.as_deref().unwrap_or_default())?;
        self.blocks(&caption.long)
    }

    fn rows(&mut self, rows: &[Row]) -> Result<(), Failure> {
        const UNITS_PER_ROW: u64 = 250;
        const UNITS_PER_CELL: u64 = 340;
        for row in rows {
            self.add(UNITS_PER_ROW)?;
            self.attr(&row.attr)?;
            for cell in &row.cells {
                self.add(UNITS_PER_CELL)?;
                self.attr(&cell.attr)?;
                self.blocks(&cell.content)?;
            }
        }
        Ok(())
    }

    fn meta(&mut self, value: &MetaValue) -> Result<(), Failure> {
        const UNITS_PER_VALUE: u64 = 1_000;
        self.add(UNITS_PER_VALUE)?;
        match value {
            MetaValue::MetaMap(values) => values.iter().try_for_each(|(name, value)| {
                self.text(name)?;
                self.meta(value)
            }),
            MetaValue::MetaList(values) => values.iter().try_for_each(|value| self.meta(value)),
            MetaValue::MetaBool(_) => Ok(()),
            MetaValue::MetaString(text) => self.text(text),
            MetaValue::MetaInlines(inlines) => self.inlines(inlines),
            MetaValue::MetaBlocks(blocks) => self.blocks(blocks),
        }
    }
}
