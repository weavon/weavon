//! Word documents (MS-DOC). The `WordDocument` stream has the text, and the
//! table stream has the structures that give each range of the text its place
//! and its format.

mod fib;
mod field;
mod lists;
mod pages;
mod pieces;
mod plc;
mod sprm;
mod story;
mod styles;
mod table;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::rc::Rc;

use weavon_ast::MetaValue;
use weavon_plugin_kit::doc::DocumentWriter;
use weavon_plugin_kit::work::{Kept, can_find_name, check_fuel, for_each, push, sort_by};
use weavon_plugin_sdk::{Failure, fueled, has_room};

use crate::bytes::{Cursor, i32_at, u16_at, units};
use crate::charset::utf16;
use crate::container::Container;
use crate::symbol::SymbolFont;
use crate::{Budget, summary};

use fib::{Fib, Part, Span};
use field::linked_bookmark;
use lists::Lists;
use pages::Pages;
use pieces::Pieces;
use plc::Plc;
use story::Story;
use styles::Styles;

pub(crate) const STREAM: &str = "WordDocument";
const DATA_STREAM: &str = "Data";

#[derive(Debug, Clone)]
enum Attachment {
    Bookmark(Rc<str>),
    Note(Span),
    Box(Span),
}

/// The attachments of a story with their positions.
type Attachments = Kept<Vec<(u32, Attachment)>>;

struct Document<'a> {
    pieces: Pieces<'a>,
    data: &'a [u8],
    character_pages: Pages<'a>,
    paragraph_pages: Pages<'a>,
    fonts: Vec<SymbolFont>,
    attachments: Attachments,
}

struct State<'a> {
    styles: Styles<'a>,
    lists: Lists,
    budget: Budget,
}

fn read_fonts(table: &[u8]) -> Vec<SymbolFont> {
    const NAME: usize = 39;
    let mut cursor = Cursor(table);
    let count = cursor.u16().unwrap_or_default();
    cursor.u16();
    let fonts = fueled(0..count).map_while(|_| {
        let len = usize::from(cursor.u8()?);
        let name = cursor.take(len)?.get(NAME..).unwrap_or_default();
        let name = utf16(units(name).take_while(|&unit| unit != 0));
        Some(SymbolFont::from_name(&name))
    });
    fonts.collect()
}

fn read_notes(
    fib: &Fib<'_>,
    table: &[u8],
    [refs, texts]: [Part; 2],
    story: Span,
    attachments: &mut Attachments,
) -> Result<(), Failure> {
    const REF: usize = 2;
    let refs = Plc::new(fib.part(table, refs), REF);
    let texts = Plc::new(fib.part(table, texts), 0);
    for number in 0..refs.len() {
        check_fuel(0)?;
        if let (Some(at), Some(text)) = (refs.position(number), texts.range(number)) {
            let text = story.place(text.start, text.end);
            push(attachments, (at, Attachment::Note(text)))?;
        }
    }
    Ok(())
}

/// Reads the text boxes with an anchor in the main text, and gives the other ones.
fn read_text_boxes(
    fib: &Fib<'_>,
    table: &[u8],
    attachments: &mut Attachments,
) -> Result<Kept<BTreeSet<Span>>, Failure> {
    const SHAPE: usize = 26;
    const TEXT_BOX: usize = 22;
    const IS_FREE: usize = 8;
    const SHAPE_ID: usize = 14;
    let texts = Plc::new(fib.part(table, Part::TextBoxes), TEXT_BOX);
    let mut boxes: Kept<BTreeMap<i32, Span>> = Kept::default();
    for number in 0..texts.len() {
        check_fuel(0)?;
        if let Some(item) = texts.item(number)
            && u16_at(item, IS_FREE) == Some(0)
            && let (Some(id), Some(text)) = (i32_at(item, SHAPE_ID), texts.range(number))
        {
            let text = fib.text_boxes.place(text.start, text.end);
            boxes.entry(id).or_insert(text);
        }
    }
    let shapes = Plc::new(fib.part(table, Part::Shapes), SHAPE);
    for number in 0..shapes.len() {
        check_fuel(0)?;
        let id = shapes.item(number).and_then(|shape| i32_at(shape, 0));
        let text = id.and_then(|id| boxes.remove(&id));
        if let (Some(at), Some(text)) = (shapes.position(number), text) {
            push(attachments, (at, Attachment::Box(text)))?;
        }
    }
    let mut rest = Kept::<BTreeSet<_>>::default();
    for_each(Kept::into_inner(boxes).into_values(), |text| {
        check_fuel(0)?;
        rest.insert(text);
        Ok(())
    })?;
    Ok(rest)
}

fn linked_bookmarks(
    fib: &Fib<'_>,
    table: &[u8],
    pieces: &Pieces<'_>,
    budget: &mut Budget,
) -> Result<Kept<BTreeSet<String>>, Failure> {
    const UNITS_PER_CHAR: u64 = 140;
    const MAX_CHAR: usize = 3;
    const FIELD: usize = 2;
    const KIND: u8 = 0x1F;
    const BEGIN: u8 = 0x13;
    let stories = [
        (Part::Fields, fib.main),
        (Part::FootnoteFields, fib.footnotes),
        (Part::EndnoteFields, fib.endnotes),
        (Part::TextBoxFields, fib.text_boxes),
    ];
    let mut names = Kept::<BTreeSet<_>>::default();
    for (part, story) in stories {
        let fields = Plc::new(fib.part(table, part), FIELD);
        for number in 0..fields.len() {
            check_fuel(0)?;
            let kind = fields.item(number).and_then(|field| field.first());
            let Some(place) = fields.range(number) else {
                continue;
            };
            if kind.is_none_or(|kind| kind & KIND != BEGIN) {
                continue;
            }
            let mut instruction = String::new();
            let mut text = pieces.text(story.place(place.start.saturating_add(1), place.end));
            while let Some(segment) = text.rest_of_piece()? {
                budget.spend_text(segment.len())?;
                check_fuel(segment.len() as u64 * UNITS_PER_CHAR)?;
                if !has_room(instruction.try_reserve(segment.len() * MAX_CHAR)) {
                    return Err(Failure::Limit);
                }
                instruction.extend(segment.chars());
                text.pass(segment);
            }
            if let Some(name) =
                linked_bookmark(&instruction).filter(|name| can_find_name(name.len()))
            {
                names.insert(name);
            }
        }
    }
    Ok(names)
}

/// Reads the bookmarks with a name in `linked`. Word makes many bookmarks for
/// its own use, and no link goes to most of them.
fn read_bookmarks(
    fib: &Fib<'_>,
    table: &[u8],
    linked: &BTreeSet<String>,
    attachments: &mut Attachments,
) -> Result<(), Failure> {
    /// The measured fuel to decode one byte of a name.
    const UNITS_PER_BYTE: u64 = 60;
    const START: usize = 4;
    const IS_UTF16: u16 = 0xFFFF;
    let starts = Plc::new(fib.part(table, Part::BookmarkStarts), START);
    let mut cursor = Cursor(fib.part(table, Part::BookmarkNames));
    if cursor.u16() != Some(IS_UTF16) {
        return Ok(());
    }
    cursor.take(4);
    for number in 0..starts.len() {
        let len = cursor.u16().map(|len| usize::from(len) * 2);
        let Some(name) = len.and_then(|len| cursor.take(len)) else {
            break;
        };
        check_fuel(name.len() as u64 * UNITS_PER_BYTE)?;
        let name = utf16(units(name));
        if can_find_name(name.len())
            && linked.contains(&name)
            && let Some(at) = starts.position(number)
        {
            push(attachments, (at, Attachment::Bookmark(name.into())))?;
        }
    }
    Ok(())
}

pub(crate) fn write(container: &Container<'_>, out: &mut dyn Write) -> Result<(), Failure> {
    const UNITS_PER_COMPARISON: u64 = 12;
    let stream = container.stream(STREAM)?;
    let fib = Fib::read(&stream)?;
    let table = container.stream(fib.table_stream())?;
    let data = if container.has(DATA_STREAM) {
        container.stream(DATA_STREAM)?
    } else {
        Vec::new()
    };
    let footnotes = [Part::FootnoteRefs, Part::FootnoteTexts];
    let endnotes = [Part::EndnoteRefs, Part::EndnoteTexts];
    let pieces = Pieces::read(&stream, fib.part(&table, Part::Pieces))?;
    let mut budget = Budget::new();
    let linked = linked_bookmarks(&fib, &table, &pieces, &mut budget)?;
    let mut attachments = Attachments::default();
    read_bookmarks(&fib, &table, &linked, &mut attachments)?;
    read_notes(&fib, &table, footnotes, fib.footnotes, &mut attachments)?;
    read_notes(&fib, &table, endnotes, fib.endnotes, &mut attachments)?;
    let other_boxes = read_text_boxes(&fib, &table, &mut attachments)?;
    sort_by(&mut attachments, UNITS_PER_COMPARISON, |(a, _), (b, _)| {
        a.cmp(b)
    });

    let document = Document {
        pieces,
        data: &data,
        character_pages: Pages::new(&stream, fib.part(&table, Part::CharacterPages)),
        paragraph_pages: Pages::new(&stream, fib.part(&table, Part::ParagraphPages)),
        fonts: read_fonts(fib.part(&table, Part::Fonts)),
        attachments,
    };
    let mut state = State {
        styles: Styles::read(fib.part(&table, Part::StyleSheet)),
        lists: Lists::read(&fib, &table),
        budget,
    };

    let mut meta = summary::read(container)?;
    let mut story = Story::new(&document, fib.main, &document.attachments);
    let (title, subtitle) = story.take_title(&mut state)?;
    for (field, inlines) in [("title", title), ("subtitle", subtitle)] {
        if !inlines.is_empty() {
            meta.insert(field, MetaValue::MetaInlines(inlines));
        }
    }
    let mut doc = DocumentWriter::start(out, meta)?;
    while story.read_paragraph(&mut state)? {
        doc.blocks(story.take_complete())?;
    }
    doc.blocks(story.finish(&mut state.budget)?)?;
    for text in other_boxes.iter() {
        doc.blocks(Story::new(&document, *text, &[]).read_all(&mut state)?)?;
    }
    doc.finish()
}
