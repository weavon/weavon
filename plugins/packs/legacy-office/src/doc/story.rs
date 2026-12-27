use weavon_ast::{Block, Inline};
use weavon_plugin_kit::text::split;
use weavon_plugin_kit::work::{Kept, append, can_hold, check_fuel, for_each, push};
use weavon_plugin_sdk::{Failure, fueled};

use crate::Budget;
use crate::bytes::index;
use crate::flow::{Flow, Role, cell_content};
use crate::inline::Runs;
use crate::symbol::SymbolFont;

use super::fib::Span;
use super::field::Fields;
use super::pieces::{CELL_MARK, PARAGRAPH_MARK, Segment, Text};
use super::sprm::{Sprm, Sprms, code, from_data};
use super::styles::{CharacterFormat, ListPlace, ParagraphStyle, StyleRole};
use super::table::{Row, RowFormat, table};
use super::{Attachment, Document, State};

const MAX_TABLE_DEPTH: usize = 16;

#[derive(Debug, Default)]
struct OpenTable {
    rows: Kept<Vec<Row>>,
    cells: Kept<Vec<Vec<Block>>>,
    flow: Flow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Paragraph,
    Cell,
    Row,
}

struct Paragraph {
    style: ParagraphStyle,
    list: ListPlace,
    table_depth: usize,
    end: End,
    row: RowFormat,
}

pub(super) struct Story<'d, 'a> {
    document: &'d Document<'a>,
    text: Text<'d, 'a>,
    attachments: &'d [(u32, Attachment)],
    fields: Fields,
    flow: Flow,
    tables: Vec<OpenTable>,
}

impl<'d, 'a> Story<'d, 'a> {
    pub(super) fn new(
        document: &'d Document<'a>,
        span: Span,
        attachments: &'d [(u32, Attachment)],
    ) -> Self {
        Story {
            document,
            text: document.pieces.text(span),
            attachments,
            fields: Fields::default(),
            flow: Flow::default(),
            tables: Vec::new(),
        }
    }

    pub(super) fn read_all(mut self, state: &mut State<'a>) -> Result<Vec<Block>, Failure> {
        while self.read_paragraph(state)? {}
        self.finish(&mut state.budget)
    }

    pub(super) fn take_complete(&mut self) -> impl Iterator<Item = Block> + '_ {
        self.flow.take_complete()
    }

    pub(super) fn finish(mut self, budget: &mut Budget) -> Result<Vec<Block>, Failure> {
        self.close_tables(0, budget)?;
        Ok(self.flow.finish())
    }

    pub(super) fn take_title(
        &mut self,
        state: &mut State<'a>,
    ) -> Result<(Vec<Inline>, Vec<Inline>), Failure> {
        let (mut title, mut subtitle) = (Kept::default(), Kept::default());
        loop {
            let Some(mark) = self.find_mark(state)? else {
                return Ok((Kept::into_inner(title), Kept::into_inner(subtitle)));
            };
            let paragraph = self.paragraph(&mark, state);
            let field = match paragraph.style.role {
                StyleRole::Title => &mut title,
                StyleRole::Subtitle => &mut subtitle,
                _ => return Ok((Kept::into_inner(title), Kept::into_inner(subtitle))),
            };
            if paragraph.table_depth > 0 || self.has_attachment_before(mark.position) {
                return Ok((Kept::into_inner(title), Kept::into_inner(subtitle)));
            }
            let (inlines, _) = self.inlines(&paragraph.style, mark.position, state)?;
            if !field.is_empty() && !inlines.is_empty() {
                push(field, Inline::LineBreak)?;
            }
            append(field, inlines)?;
        }
    }

    fn has_attachment_before(&self, position: u32) -> bool {
        let next = self.attachments.first();
        next.is_some_and(|(at, attachment)| {
            *at <= position && !matches!(attachment, Attachment::Bookmark(_))
        })
    }

    pub(super) fn read_paragraph(&mut self, state: &mut State<'a>) -> Result<bool, Failure> {
        let Some(mark) = self.find_mark(state)? else {
            return Ok(false);
        };
        let paragraph = self.paragraph(&mark, state);
        if paragraph.table_depth > MAX_TABLE_DEPTH {
            return Err(Failure::Limit);
        }
        let (inlines, boxes) = self.inlines(&paragraph.style, mark.position, state)?;
        self.close_tables(paragraph.table_depth, &mut state.budget)?;
        while self.tables.len() < paragraph.table_depth {
            self.tables.push(OpenTable::default());
        }
        if paragraph.end == End::Row {
            state.budget.spend_cells(paragraph.row.len())?;
            if let Some(table) = self.tables.last_mut() {
                table.flow = Flow::default();
                let row = Row {
                    format: paragraph.row,
                    cells: std::mem::take(&mut table.cells),
                };
                push(&mut table.rows, row)?;
            }
            return Ok(true);
        }
        let is_empty = inlines.is_empty();
        let list = (!is_empty)
            .then_some(paragraph.list)
            .and_then(|place| state.lists.count(place));
        let role = match (paragraph.style.role, list) {
            (StyleRole::Heading(level), _) => Role::Heading(level),
            (_, Some(item)) => Role::Item(item),
            (StyleRole::Quote, None) => Role::Quote,
            (StyleRole::Body | StyleRole::Title | StyleRole::Subtitle, None) => Role::Body,
        };
        let flow = self.current_flow();
        flow.paragraph(role, inlines);
        for text in boxes {
            let blocks = Story::new(self.document, text, &[]).read_all(state)?;
            let flow = self.current_flow();
            for_each(blocks, |block| {
                check_fuel(0)?;
                flow.block(block);
                Ok(())
            })?;
        }
        if paragraph.end == End::Cell
            && let Some(table) = self.tables.last_mut()
        {
            let content = std::mem::take(&mut table.flow).finish();
            push(&mut table.cells, cell_content(content))?;
        }
        Ok(true)
    }

    fn current_flow(&mut self) -> &mut Flow {
        let table = self.tables.last_mut();
        table.map_or(&mut self.flow, |table| &mut table.flow)
    }

    fn close_tables(&mut self, depth: usize, budget: &mut Budget) -> Result<(), Failure> {
        while self.tables.len() > depth
            && let Some(mut open) = self.tables.pop()
        {
            let rest = open.flow.finish();
            if !rest.is_empty() {
                push(&mut open.cells, cell_content(rest))?;
            }
            if !open.cells.is_empty() {
                let row = Row {
                    format: RowFormat::default(),
                    cells: open.cells,
                };
                push(&mut open.rows, row)?;
            }
            if !open.rows.is_empty() {
                let table = table(open.rows, budget)?;
                self.current_flow().block(table);
            }
        }
        Ok(())
    }

    fn find_mark(&self, state: &State<'a>) -> Result<Option<Mark<'a>>, Failure> {
        let mut text = self.text.clone();
        let mut last = None;
        while let Some(segment) = text.rest_of_piece()? {
            for (ch, place) in segment.marks() {
                check_fuel(0)?;
                if ch != PARAGRAPH_MARK || !self.is_deleted(&place, state) {
                    return Ok(Some(Mark {
                        position: place.start,
                        ch,
                        place,
                    }));
                }
            }
            text.pass(segment);
            last = Some(segment);
        }
        Ok(last.map(|segment| Mark {
            position: text.position(),
            ch: PARAGRAPH_MARK,
            place: segment.last(),
        }))
    }

    fn is_deleted(&self, mark: &Segment<'a>, state: &State<'a>) -> bool {
        let (_, sprms) = self.document.character_pages.characters(mark.offset);
        let format = CharacterFormat::default();
        let format = state
            .styles
            .characters(&format, [sprms, mark.format.bytes()]);
        format.is_deleted
    }

    fn paragraph(&self, mark: &Mark<'a>, state: &mut State<'a>) -> Paragraph {
        let run = self.document.paragraph_pages.paragraph(mark.place.offset);
        let mut style = run.style;
        let more = Sprms::new(run.sprms)
            .find(|sprm| sprm.code == code::MORE_SPRMS)
            .map(|sprm| from_data(self.document.data, sprm.u32()));
        let modifiers = [
            run.sprms,
            more.unwrap_or_default(),
            mark.place.format.bytes(),
        ];
        let sprms = || modifiers.into_iter().flat_map(Sprms::new);
        if let Some(sprm) = sprms().find(|sprm| sprm.code == code::PARAGRAPH_STYLE) {
            style = sprm.u16();
        }
        let style = state.styles.paragraph(style);
        let mut list = style.list;
        let mut place = TablePlace::default();
        let mut row = RowFormat::default();
        for sprm in sprms() {
            list.apply(sprm);
            place.apply(sprm);
            row.apply(sprm);
        }
        Paragraph {
            style,
            list,
            table_depth: place.depth(),
            end: place.end(mark.ch),
            row,
        }
    }

    fn inlines(
        &mut self,
        style: &ParagraphStyle,
        end: u32,
        state: &mut State<'a>,
    ) -> Result<(Vec<Inline>, Vec<Span>), Failure> {
        /// The measured fuel to decode a character and to copy it to its run.
        const UNITS_PER_CHAR: u64 = 150;
        const LONG_RUN: usize = 128 << 10;
        const MEMORY_PER_CHAR: usize = 6;
        let mut runs = Runs::default();
        let mut boxes = Vec::new();
        while let Some(rest) = self.text.rest_of_piece()? {
            check_fuel(0)?;
            self.attach(rest.start, &mut runs, &mut boxes, state)?;
            if rest.start >= end {
                state.budget.spend_text(1)?;
                self.text.pass(rest.take(1));
                break;
            }
            let next = self.attachments.first().map_or(end, |(at, _)| end.min(*at));
            let pages = &self.document.character_pages;
            let (offsets, sprms) = pages.characters(rest.offset);
            let run = rest
                .take(index(next - rest.start))
                .take(rest.len_to(offsets.end));
            state.budget.spend_text(run.len())?;
            check_fuel(run.len() as u64 * UNITS_PER_CHAR)?;
            if run.len() > LONG_RUN && !can_hold(run.len() * MEMORY_PER_CHAR) {
                return Err(Failure::Limit);
            }
            let modifiers = [sprms, run.format.bytes()];
            let format = state.styles.characters(&style.characters, modifiers);
            self.run(run, &format, style, &mut runs)?;
            self.text.pass(run);
        }
        Ok((runs.into_inlines(), boxes))
    }

    fn attach(
        &mut self,
        position: u32,
        runs: &mut Runs,
        boxes: &mut Vec<Span>,
        state: &mut State<'a>,
    ) -> Result<(), Failure> {
        while let [(at, attachment), rest @ ..] = self.attachments
            && *at <= position
        {
            check_fuel(0)?;
            self.attachments = rest;
            match attachment {
                Attachment::Bookmark(name) => runs.anchor(name.clone()),
                Attachment::Box(text) => push(boxes, *text)?,
                Attachment::Note(text) => {
                    let note = Story::new(self.document, *text, &[]).read_all(state)?;
                    if !note.is_empty() {
                        runs.note(note);
                    }
                }
            }
        }
        Ok(())
    }

    fn run(
        &mut self,
        text: Segment<'a>,
        format: &CharacterFormat,
        paragraph: &ParagraphStyle,
        runs: &mut Runs,
    ) -> Result<(), Failure> {
        const FIELD_BEGIN: char = '\u{13}';
        const FIELD_SEPARATOR: char = '\u{14}';
        const FIELD_END: char = '\u{15}';
        const SYMBOL: char = '(';
        if !format.is_special {
            self.show(text.chars(), format, paragraph, runs);
            return Ok(());
        }
        for ch in fueled(text.chars()) {
            match (ch, format.symbol) {
                (FIELD_BEGIN, _) => self.fields.begin()?,
                (FIELD_SEPARATOR, _) => self.fields.separate(),
                (FIELD_END, _) => self.fields.end(),
                (SYMBOL, Some(symbol)) => {
                    let format = CharacterFormat {
                        font: Some(symbol.font),
                        ..*format
                    };
                    let ch = char::from_u32(symbol.unit.into());
                    let ch = ch.unwrap_or(char::REPLACEMENT_CHARACTER);
                    self.show(std::iter::once(ch), &format, paragraph, runs);
                }
                // A picture, a note mark, or a comment mark.
                _ => {}
            }
        }
        Ok(())
    }

    fn show(
        &mut self,
        text: impl Iterator<Item = char>,
        format: &CharacterFormat,
        paragraph: &ParagraphStyle,
        runs: &mut Runs,
    ) {
        const LINE_BREAK: char = '\u{B}';
        const LINE_BREAK_TEXT: &str = "\u{B}";
        if format.is_deleted || format.is_hidden && !self.fields.is_in_instruction() {
            return;
        }
        let font = format.font.map(usize::from);
        let font = font.and_then(|font| self.document.fonts.get(font));
        let font: SymbolFont = font.copied().unwrap_or_default();
        let text = text.filter_map(|ch| match ch {
            '\u{1E}' => Some('\u{2011}'),
            LINE_BREAK | '\t' => Some(ch),
            '\u{AD}' => None,
            ch if ch.is_control() => None,
            ch => font.decode(ch),
        });
        let text: String = text.collect();
        if !self.fields.shows(&text) {
            return;
        }
        let link = self.fields.link();
        let style = format.emphasis(&paragraph.characters);
        for (number, line) in split(&text, LINE_BREAK_TEXT).enumerate() {
            if number > 0 {
                runs.line_break(link);
            }
            runs.push_str(line, style, link);
        }
    }
}

struct Mark<'a> {
    position: u32,
    ch: char,
    place: Segment<'a>,
}

#[derive(Debug, Default)]
struct TablePlace {
    is_in_table: bool,
    depth: Option<i32>,
    is_row_end: bool,
    is_inner_cell_end: bool,
    is_inner_row_end: bool,
}

impl TablePlace {
    fn apply(&mut self, sprm: Sprm<'_>) {
        match sprm.code {
            code::IN_TABLE => self.is_in_table = sprm.u8() != 0,
            code::ROW_END => self.is_row_end = sprm.u8() != 0,
            code::INNER_CELL => self.is_inner_cell_end = sprm.u8() != 0,
            code::INNER_ROW_END => self.is_inner_row_end = sprm.u8() != 0,
            code::TABLE_DEPTH => self.depth = Some(sprm.u32().cast_signed()),
            code::TABLE_DEPTH_CHANGE => {
                let depth = self.depth.unwrap_or(i32::from(self.is_in_table));
                self.depth = Some(depth.saturating_add(sprm.u32().cast_signed()));
            }
            _ => {}
        }
    }

    fn depth(&self) -> usize {
        let depth = self.depth.and_then(|depth| u32::try_from(depth).ok());
        index(depth.unwrap_or_default()).max(usize::from(self.is_in_table))
    }

    fn end(&self, mark: char) -> End {
        match mark {
            CELL_MARK if self.is_row_end => End::Row,
            CELL_MARK => End::Cell,
            _ if self.is_inner_row_end => End::Row,
            _ if self.is_inner_cell_end => End::Cell,
            _ => End::Paragraph,
        }
    }
}
