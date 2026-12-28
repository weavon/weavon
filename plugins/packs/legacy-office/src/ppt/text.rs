use std::collections::BTreeMap;
use std::rc::Rc;

use weavon_ast::{Block, Inline, ListNumberDelim, ListNumberStyle};
use weavon_plugin_kit::work::{Kept, check_fuel, push, sort_by};
use weavon_plugin_sdk::{Failure, fueled, proceed};

use crate::Budget;
use crate::bytes::{Cursor, index, u32_at, units};
use crate::charset::cp1252;
use crate::flow::{Flow, Item, Marker, Role};
use crate::inline::{Runs, Script, Style};
use crate::symbol::SymbolFont;

use super::record::{Record, find, kind, records};

const MAX_LEVEL: usize = 5;

/// The `TextTypeEnum` of MS-PPT section 2.13.33.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TextKind {
    Title,
    Body,
    Notes,
    Other,
    CenterBody,
    CenterTitle,
    HalfBody,
    QuarterBody,
}

impl TextKind {
    fn new(kind: u32) -> Self {
        match kind {
            0 => TextKind::Title,
            1 => TextKind::Body,
            2 => TextKind::Notes,
            5 => TextKind::CenterBody,
            6 => TextKind::CenterTitle,
            7 => TextKind::HalfBody,
            8 => TextKind::QuarterBody,
            _ => TextKind::Other,
        }
    }

    pub(super) fn is_title(self) -> bool {
        matches!(self, TextKind::Title | TextKind::CenterTitle)
    }

    fn base(self) -> Self {
        match self {
            TextKind::CenterTitle => TextKind::Title,
            TextKind::CenterBody | TextKind::HalfBody | TextKind::QuarterBody => TextKind::Body,
            other => other,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Chars<'a> {
    Utf16(&'a [u8]),
    Bytes(&'a [u8]),
}

/// A character of the text that the program replaces when it shows the
/// slide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    SlideNumber,
    /// A date, a header, or a footer. The file has no text for it.
    Other,
}

#[derive(Debug)]
struct LinkRange {
    start: u32,
    end: u32,
    link: u32,
}

#[derive(Debug)]
pub(super) struct TextBody<'a> {
    pub(super) kind: TextKind,
    chars: Chars<'a>,
    formatting: &'a [u8],
    pub(super) numbering: &'a [u8],
    links: Vec<LinkRange>,
    fields: Vec<(u32, Field)>,
}

impl<'a> TextBody<'a> {
    fn new(kind: TextKind) -> Self {
        TextBody {
            kind,
            chars: Chars::Bytes(&[]),
            formatting: &[],
            numbering: &[],
            links: Vec::new(),
            fields: Vec::new(),
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct TextBodies<'a> {
    bodies: Kept<Vec<TextBody<'a>>>,
    hyperlink: Option<u32>,
}

impl<'a> TextBodies<'a> {
    pub(super) fn finish(mut self) -> Kept<Vec<TextBody<'a>>> {
        const UNITS_PER_COMPARISON: u64 = 12;
        for text in fueled(self.bodies.iter_mut()) {
            sort_by(&mut text.links, UNITS_PER_COMPARISON, |a, b| {
                a.start.cmp(&b.start)
            });
            sort_by(&mut text.fields, UNITS_PER_COMPARISON, |(a, _), (b, _)| {
                a.cmp(b)
            });
        }
        self.bodies
    }

    pub(super) fn record(&mut self, record: Record<'a>) -> Result<(), Failure> {
        const CLICK: u16 = 0;
        let body = record.body;
        if record.kind == kind::TEXT_HEADER_ATOM {
            let text = u32_at(body, 0).ok_or(Failure::Malformed)?;
            return push(&mut self.bodies, TextBody::new(TextKind::new(text)));
        }
        let Some(text) = self.bodies.last_mut() else {
            return Ok(());
        };
        match record.kind {
            kind::TEXT_CHARS_ATOM => text.chars = Chars::Utf16(body),
            kind::TEXT_BYTES_ATOM => text.chars = Chars::Bytes(body),
            kind::STYLE_TEXT_PROP_ATOM => text.formatting = body,
            kind::INTERACTIVE_INFO if record.instance == CLICK => {
                let info = find(body, kind::INTERACTIVE_INFO_ATOM)?;
                self.hyperlink = info.and_then(|info| u32_at(info, 4));
            }
            kind::TEXT_INTERACTIVE_INFO_ATOM if record.instance == CLICK => {
                if let Some(link) = self.hyperlink.take()
                    && let (Some(start), Some(end)) = (u32_at(body, 0), u32_at(body, 4))
                {
                    push(&mut text.links, LinkRange { start, end, link })?;
                }
            }
            kind::SLIDE_NUMBER_ATOM => {
                if let Some(at) = u32_at(body, 0) {
                    push(&mut text.fields, (at, Field::SlideNumber))?;
                }
            }
            kind::DATE_TIME_ATOM
            | kind::GENERIC_DATE_ATOM
            | kind::HEADER_ATOM
            | kind::FOOTER_ATOM
            | kind::RTF_DATE_TIME_ATOM => {
                if let Some(at) = u32_at(body, 0) {
                    push(&mut text.fields, (at, Field::Other))?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// Returns the records that PowerPoint 2000 adds to a shape or to the
/// document, from the `ProgTags` container of the shape or of the document.
pub(super) fn powerpoint_9_tag(container: &[u8]) -> Result<Option<&[u8]>, Failure> {
    const TAG: &str = "___PPT9";
    let Some(tags) = find(container, kind::PROG_TAGS)? else {
        return Ok(None);
    };
    for tag in records(tags) {
        let tag = tag?;
        if tag.kind != kind::PROG_BINARY_TAG {
            continue;
        }
        let name = find(tag.body, kind::C_STRING)?.unwrap_or_default();
        if units(name).eq(TAG.encode_utf16()) {
            return find(tag.body, kind::BINARY_TAG_DATA);
        }
    }
    Ok(None)
}

#[derive(Debug, Clone, Default)]
pub(super) struct Bullets([[Option<bool>; MAX_LEVEL]; 9]);

impl Bullets {
    pub(super) fn read(container: &[u8]) -> Result<Self, Failure> {
        let mut bullets = Bullets::default();
        for record in records(container) {
            let record = record?;
            if record.kind == kind::TEXT_MASTER_STYLE_ATOM
                && let Some(levels) = bullets.0.get_mut(usize::from(record.instance))
            {
                let _: Option<()> = read_levels(record.instance, record.body, levels);
            }
        }
        Ok(bullets)
    }

    fn get(&self, kind: TextKind, level: usize) -> Option<bool> {
        let of = |kind: TextKind| {
            let number = match kind {
                TextKind::Title => 0,
                TextKind::Body => 1,
                TextKind::Notes => 2,
                TextKind::Other => 4,
                TextKind::CenterBody => 5,
                TextKind::CenterTitle => 6,
                TextKind::HalfBody => 7,
                TextKind::QuarterBody => 8,
            };
            self.0.get(number)?.get(level).copied().flatten()
        };
        of(kind).or_else(|| of(kind.base()))
    }
}

fn read_levels(instance: u16, body: &[u8], levels: &mut [Option<bool>]) -> Option<()> {
    const FIRST_WITH_LEVEL_NUMBERS: u16 = 5;
    let mut cursor = Cursor(body);
    let count = cursor.u16()?;
    for number in 0..count {
        proceed(0).then_some(())?;
        let level = if instance >= FIRST_WITH_LEVEL_NUMBERS {
            cursor.u16()?
        } else {
            number
        };
        let bullet = paragraph_format(&mut cursor)?;
        character_format(&mut cursor)?;
        *levels.get_mut(usize::from(level))? = bullet;
    }
    Some(())
}

/// Reads a `TextPFException` and returns whether the paragraph has a bullet.
fn paragraph_format(cursor: &mut Cursor<'_>) -> Option<Option<bool>> {
    const HAS_BULLET: u32 = 1;
    const BEFORE_TABS: [(u32, usize); 11] = [
        (1 << 7, 2),
        (1 << 4, 2),
        (1 << 6, 2),
        (1 << 5, 4),
        (1 << 11, 2),
        (1 << 12, 2),
        (1 << 13, 2),
        (1 << 14, 2),
        (1 << 8, 2),
        (1 << 10, 2),
        (1 << 15, 2),
    ];
    const TAB_STOPS: u32 = 1 << 20;
    const TAB_STOP: usize = 4;
    const AFTER_TABS: [(u32, usize); 3] = [(1 << 16, 2), (0b111 << 17, 2), (1 << 21, 2)];
    let masks = cursor.u32()?;
    let flags = if masks & 0xF == 0 { 0 } else { cursor.u16()? };
    let skip = |cursor: &mut Cursor<'_>, fields: &[(u32, usize)]| {
        let present = fields.iter().filter(|(mask, _)| masks & mask != 0);
        cursor.take(present.map(|(_, size)| size).sum()).map(drop)
    };
    skip(cursor, &BEFORE_TABS)?;
    if masks & TAB_STOPS != 0 {
        let count = usize::from(cursor.u16()?);
        cursor.take(count * TAB_STOP)?;
    }
    skip(cursor, &AFTER_TABS)?;
    Some((masks & HAS_BULLET != 0).then_some(flags & 1 != 0))
}

#[derive(Debug, Clone, Copy, Default)]
struct CharacterFormat {
    style: Style,
    symbol_font: Option<u16>,
    group: u16,
}

/// Reads a `TextCFException`.
fn character_format(cursor: &mut Cursor<'_>) -> Option<CharacterFormat> {
    const BOLD: u16 = 1;
    const ITALIC: u16 = 1 << 1;
    const UNDERLINE: u16 = 1 << 2;
    const STYLE_FIELD: u32 = 0b11_1110_1011_0111;
    const FONT: u32 = 1 << 16;
    const OLD_EAST_ASIAN_FONT: u32 = 1 << 21;
    const ANSI_FONT: u32 = 1 << 22;
    const SYMBOL_FONT: u32 = 1 << 23;
    const SIZE: u32 = 1 << 17;
    const COLOR: u32 = 1 << 18;
    const POSITION: u32 = 1 << 19;
    let masks = cursor.u32()?;
    let mut field = |mask: u32| {
        let is_present = masks & mask != 0;
        is_present
            .then(|| cursor.u16())
            .map_or(Some(None), |field| field.map(Some))
    };
    let flags = field(STYLE_FIELD)?.unwrap_or_default();
    let font = field(FONT)?;
    field(OLD_EAST_ASIAN_FONT)?;
    field(ANSI_FONT)?;
    let symbol_font = field(SYMBOL_FONT)?.or(font);
    field(SIZE)?;
    // The color has two fields of this size.
    field(COLOR)?;
    field(COLOR)?;
    let position = field(POSITION)?.unwrap_or_default().cast_signed();
    let has = |flag: u16| masks & u32::from(flag) != 0 && flags & flag != 0;
    Some(CharacterFormat {
        style: Style {
            bold: has(BOLD),
            italic: has(ITALIC),
            underline: has(UNDERLINE),
            strike: false,
            script: match position {
                ..0 => Script::Subscript,
                0 => Script::Baseline,
                1.. => Script::Superscript,
            },
        },
        symbol_font,
        group: flags >> 10 & 0xF,
    })
}

#[derive(Debug, Clone, Copy, Default)]
struct ParagraphFormat {
    level: usize,
    bullet: Option<bool>,
}

#[derive(Debug)]
struct Ranges<T>(Vec<(usize, T)>);

impl<T: Copy + Default> Ranges<T> {
    fn end(&self) -> usize {
        self.0.last().map_or(0, |(end, _)| *end)
    }

    fn push(&mut self, count: u32, value: T) -> Option<()> {
        let end = self.end().saturating_add(index(count));
        push(&mut self.0, (end, value)).ok()
    }

    fn walk(&self) -> Walk<'_, T> {
        Walk(&self.0)
    }
}

struct Walk<'r, T>(&'r [(usize, T)]);

impl<T: Copy + Default> Walk<'_, T> {
    fn at(&mut self, position: usize) -> T {
        while let [(end, _), rest @ ..] = self.0
            && *end <= position
            && proceed(0)
        {
            self.0 = rest;
        }
        self.0.first().map(|(_, value)| *value).unwrap_or_default()
    }
}

struct Formatting {
    paragraphs: Ranges<ParagraphFormat>,
    characters: Ranges<CharacterFormat>,
    numbers: Ranges<Option<Number>>,
}

impl Formatting {
    /// `length` is the number of characters with the paragraph mark at the
    /// end, which the text of the file does not have.
    fn read(text: &TextBody<'_>, length: usize) -> Self {
        let mut formatting = Formatting {
            paragraphs: Ranges(Vec::new()),
            characters: Ranges(Vec::new()),
            numbers: Ranges(Vec::new()),
        };
        let _: Option<()> = formatting.read_runs(Cursor(text.formatting), length);
        let _: Option<()> = formatting.read_numbers(Cursor(text.numbering), length);
        formatting
    }

    fn read_runs(&mut self, mut cursor: Cursor<'_>, length: usize) -> Option<()> {
        while self.paragraphs.end() < length {
            proceed(0).then_some(())?;
            let count = cursor.u32()?;
            let level = usize::from(cursor.u16()?).min(MAX_LEVEL - 1);
            let bullet = paragraph_format(&mut cursor)?;
            self.paragraphs
                .push(count, ParagraphFormat { level, bullet })?;
        }
        while self.characters.end() < length {
            proceed(0).then_some(())?;
            let count = cursor.u32()?;
            self.characters
                .push(count, character_format(&mut cursor)?)?;
        }
        Some(())
    }

    /// Gives each sequence of characters with the same group its item of the
    /// `StyleTextProp9Atom`. The item `i` is for a sequence with the group
    /// `i % 16`, so an item for another group belongs to no sequence.
    fn read_numbers(&mut self, mut cursor: Cursor<'_>, length: usize) -> Option<()> {
        const UNITS_PER_COMPARED_RUN: u64 = 15;
        let mut items = (0..16).cycle();
        let whole = [(length, CharacterFormat::default())];
        let runs = if self.characters.0.is_empty() {
            whole.as_slice()
        } else {
            &self.characters.0
        };
        proceed(runs.len() as u64 * UNITS_PER_COMPARED_RUN).then_some(())?;
        for sequence in runs.chunk_by(|(_, a), (_, b)| a.group == b.group) {
            let &(end, CharacterFormat { group, .. }) = sequence.last()?;
            proceed(0).then_some(())?;
            let mut number = read_number(&mut cursor)?;
            while items.next()? != group {
                number = read_number(&mut cursor)?;
            }
            push(&mut self.numbers.0, (end, number)).ok()?;
        }
        Some(())
    }
}

#[derive(Debug, Clone, Copy)]
struct Number {
    scheme: u16,
    start: u16,
}

/// Reads a `StyleTextProp9`.
fn read_number(cursor: &mut Cursor<'_>) -> Option<Option<Number>> {
    const PICTURE: u32 = 1 << 23;
    const SCHEME: u32 = 1 << 24;
    const HAS_NUMBER: u32 = 1 << 25;
    const CHARACTER_GROUP: u32 = 1 << 20;
    const DEFAULT: Number = Number {
        scheme: 3,
        start: 1,
    };
    let masks = cursor.u32()?;
    if masks & PICTURE != 0 {
        cursor.take(2)?;
    }
    let has_number = masks & HAS_NUMBER != 0 && cursor.u16()? != 0;
    let number = if masks & SCHEME == 0 {
        DEFAULT
    } else {
        Number {
            scheme: cursor.u16()?,
            start: cursor.u16()?,
        }
    };
    if cursor.u32()? & CHARACTER_GROUP != 0 {
        cursor.take(4)?;
    }
    skip_special_info(cursor)?;
    Some(has_number.then_some(number))
}

/// Skips a `TextSIException`.
fn skip_special_info(cursor: &mut Cursor<'_>) -> Option<()> {
    const FIELDS: [(u32, usize); 5] = [(1, 2), (1 << 1, 2), (1 << 2, 2), (1 << 6, 2), (1 << 5, 4)];
    const SMART_TAGS: u32 = 1 << 9;
    let masks = cursor.u32()?;
    let present = FIELDS.iter().filter(|(mask, _)| masks & mask != 0);
    cursor.take(present.map(|(_, size)| size).sum())?;
    if masks & SMART_TAGS != 0 {
        let count = index(cursor.u32()?);
        cursor.take(count.checked_mul(4)?)?;
    }
    Some(())
}

/// The marker of a number scheme of MS-PPT section 2.13.28. A scheme with
/// digits or letters that Pandoc has no style for gives decimal numbers.
fn marker(scheme: u16) -> Marker {
    use ListNumberDelim::{OneParen, Period, TwoParens};
    use ListNumberStyle::{Decimal, LowerAlpha, LowerRoman, UpperAlpha, UpperRoman};
    let (style, delim) = match scheme {
        0 => (LowerAlpha, Period),
        1 => (UpperAlpha, Period),
        2 => (Decimal, OneParen),
        4 => (LowerRoman, TwoParens),
        5 => (LowerRoman, OneParen),
        6 => (LowerRoman, Period),
        7 => (UpperRoman, Period),
        8 => (LowerAlpha, TwoParens),
        9 => (LowerAlpha, OneParen),
        10 => (UpperAlpha, TwoParens),
        11 => (UpperAlpha, OneParen),
        12 => (Decimal, TwoParens),
        14 => (UpperRoman, TwoParens),
        15 => (UpperRoman, OneParen),
        _ => (Decimal, Period),
    };
    Marker::Number(style, delim)
}

pub(super) struct TextContext<'c> {
    pub(super) bullets: [Option<&'c Bullets>; 2],
    pub(super) links: &'c BTreeMap<u32, Rc<str>>,
    pub(super) fonts: &'c [SymbolFont],
    pub(super) slide_number: usize,
}

impl TextContext<'_> {
    fn has_bullet(&self, kind: TextKind, format: ParagraphFormat) -> bool {
        format
            .bullet
            .or_else(|| {
                let mut bullets = self.bullets.iter().flatten();
                bullets.find_map(|bullets| bullets.get(kind, format.level))
            })
            .unwrap_or(kind.base() == TextKind::Body && kind != TextKind::CenterBody)
    }

    pub(super) fn title(
        &self,
        text: &TextBody<'_>,
        budget: &mut Budget,
    ) -> Result<Vec<Inline>, Failure> {
        let mut runs = Runs::default();
        self.characters(text, budget, |character| match character {
            Character::Text(ch, style, link) => runs.push(ch, style, link),
            Character::LineBreak(link) => runs.push(' ', Style::default(), link),
            Character::ParagraphEnd(..) => runs.push(' ', Style::default(), None),
        })?;
        Ok(runs.into_inlines())
    }

    pub(super) fn blocks(
        &self,
        text: &TextBody<'_>,
        budget: &mut Budget,
    ) -> Result<Vec<Block>, Failure> {
        let mut flow = Flow::default();
        let mut runs = Runs::default();
        self.characters(text, budget, |character| match character {
            Character::Text(ch, style, link) => runs.push(ch, style, link),
            Character::LineBreak(link) => runs.line_break(link),
            Character::ParagraphEnd(format, number) => {
                let role = if self.has_bullet(text.kind, format) {
                    Role::Item(Item {
                        list: 0,
                        level: format.level as u8,
                        marker: number.map_or(Marker::Bullet, |number| marker(number.scheme)),
                        number: number.map_or(1, |number| number.start.into()),
                    })
                } else {
                    Role::Body
                };
                flow.paragraph(role, std::mem::take(&mut runs).into_inlines());
            }
        })?;
        Ok(flow.finish())
    }

    fn characters(
        &self,
        text: &TextBody<'_>,
        budget: &mut Budget,
        mut show: impl FnMut(Character<'_>),
    ) -> Result<(), Failure> {
        let (length, mut decoded): (_, Box<dyn Iterator<Item = char>>) = match text.chars {
            Chars::Bytes(bytes) => (bytes.len(), Box::new(bytes.iter().copied().map(cp1252))),
            Chars::Utf16(bytes) => {
                let decoded = char::decode_utf16(units(bytes));
                let decoded = decoded.map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER));
                (bytes.len() / 2, Box::new(decoded))
            }
        };
        budget.spend_text(length)?;
        let formatting = Formatting::read(text, length + 1);
        let mut formats = formatting.characters.walk();
        let mut fields = text.fields.iter().peekable();
        let mut links = Links {
            ranges: &text.links,
            targets: self.links,
        };
        let mut paragraphs = formatting.paragraphs.walk();
        let mut numbers = formatting.numbers.walk();
        let mut paragraph_start = 0;
        let mut position = 0;
        let mut ask_at = 0;
        loop {
            const ASKED_CHARS: usize = 64;
            if position >= ask_at {
                check_fuel(0)?;
                ask_at = position + ASKED_CHARS;
            }
            let ch = decoded.next();
            if matches!(ch, None | Some('\r')) {
                let format = paragraphs.at(paragraph_start);
                show(Character::ParagraphEnd(format, numbers.at(paragraph_start)));
            }
            let Some(ch) = ch else {
                return Ok(());
            };
            let link = links.at(position);
            let CharacterFormat {
                style, symbol_font, ..
            } = formats.at(position);
            while fields.next_if(|(at, _)| index(*at) < position).is_some() && proceed(0) {}
            let field = fields.next_if(|(at, _)| index(*at) == position);
            match (field, ch) {
                (Some((_, Field::SlideNumber)), _) => {
                    let number = self.slide_number.to_string();
                    budget.spend_text(number.len())?;
                    for digit in number.chars() {
                        show(Character::Text(digit, style, link));
                    }
                }
                (Some((_, Field::Other)), _) => {}
                (None, '\r') => paragraph_start = position + 1,
                (None, '\u{B}') => show(Character::LineBreak(link)),
                (None, ch) if ch.is_control() && ch != '\t' => {}
                (None, ch) => {
                    let font = symbol_font.and_then(|font| self.fonts.get(usize::from(font)));
                    if let Some(ch) = font.copied().unwrap_or_default().decode(ch) {
                        show(Character::Text(ch, style, link));
                    }
                }
            }
            position += ch.len_utf16();
        }
    }
}

enum Character<'l> {
    Text(char, Style, Option<&'l Rc<str>>),
    LineBreak(Option<&'l Rc<str>>),
    ParagraphEnd(ParagraphFormat, Option<Number>),
}

struct Links<'l> {
    ranges: &'l [LinkRange],
    targets: &'l BTreeMap<u32, Rc<str>>,
}

impl<'l> Links<'l> {
    fn at(&mut self, position: usize) -> Option<&'l Rc<str>> {
        while let [range, rest @ ..] = self.ranges
            && index(range.end) <= position
            && proceed(0)
        {
            self.ranges = rest;
        }
        let range = self.ranges.first()?;
        (index(range.start) <= position)
            .then(|| self.targets.get(&range.link))
            .flatten()
    }
}
