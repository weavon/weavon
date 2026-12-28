use weavon_ast::{Block, Inline};
use weavon_plugin_kit::work::{Kept, append, check_fuel, push};
use weavon_plugin_sdk::{Failure, fueled, proceed};

use crate::Budget;
use crate::bytes::{i32_at, u16_at, u32_at};
use crate::flow::cell_content;
use crate::grid::{self, Edges, Placed, Size};

use super::record::{Record, find, find_path, kind, records};
use super::text::{TextBodies, TextBody, TextContext, TextKind, powerpoint_9_tag};

const MAX_GROUP_DEPTH: usize = 32;
const HEADER_ROWS: usize = 1;

enum Shape<'a> {
    Text(TextBody<'a>),
    Table(Kept<Vec<TableCell<'a>>>),
}

struct TableCell<'a> {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    text: Option<TextBody<'a>>,
}

pub(super) struct Shapes<'a, 'o> {
    shapes: Kept<Vec<Shape<'a>>>,
    outline: &'o mut [Option<TextBody<'a>>],
}

impl<'a, 'o> Shapes<'a, 'o> {
    pub(super) fn read(
        page: &'a [u8],
        outline: &'o mut [Option<TextBody<'a>>],
    ) -> Result<Self, Failure> {
        let mut shapes = Shapes {
            shapes: Kept::default(),
            outline,
        };
        let path = [
            kind::DRAWING,
            kind::OFFICE_ART_DRAWING,
            kind::OFFICE_ART_GROUP,
        ];
        if let Some(group) = find_path(page, &path)? {
            shapes.group(group, 0)?;
        }
        for text in shapes.outline.iter_mut().filter_map(Option::take) {
            check_fuel(0)?;
            push(&mut shapes.shapes, Shape::Text(text))?;
        }
        Ok(shapes)
    }

    fn group(&mut self, group: &'a [u8], depth: usize) -> Result<(), Failure> {
        if depth == MAX_GROUP_DEPTH {
            return Err(Failure::Limit);
        }
        if is_table(group)? {
            let mut cells = Kept::<Vec<_>>::default();
            for shape in records(group) {
                let shape = shape?;
                if shape.kind == kind::OFFICE_ART_SHAPE
                    && let Some(cell) = self.table_cell(shape)?
                {
                    push(&mut cells, cell)?;
                }
            }
            return push(&mut self.shapes, Shape::Table(cells));
        }
        for child in records(group) {
            let child = child?;
            match child.kind {
                kind::OFFICE_ART_GROUP => self.group(child.body, depth + 1)?,
                kind::OFFICE_ART_SHAPE => {
                    if let Some(text) = self.shape_text(child.body)? {
                        push(&mut self.shapes, Shape::Text(text))?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn table_cell(&mut self, shape: Record<'a>) -> Result<Option<TableCell<'a>>, Failure> {
        let Some(anchor) = find(shape.body, kind::OFFICE_ART_CHILD_ANCHOR)? else {
            return Ok(None);
        };
        let side = |number: usize| i32_at(anchor, number * 4).ok_or(Failure::Malformed);
        let cell = TableCell {
            left: side(0)?,
            top: side(1)?,
            right: side(2)?,
            bottom: side(3)?,
            text: self.shape_text(shape.body)?,
        };
        // The borders of the table are lines, so they have no area.
        Ok((cell.left < cell.right && cell.top < cell.bottom).then_some(cell))
    }

    fn shape_text(&mut self, shape: &'a [u8]) -> Result<Option<TextBody<'a>>, Failure> {
        const DELETED: u32 = 1 << 3;
        let properties = find(shape, kind::OFFICE_ART_FSP)?.and_then(|fsp| u32_at(fsp, 4));
        if properties.is_some_and(|flags| flags & DELETED != 0) {
            return Ok(None);
        }
        let Some(textbox) = find(shape, kind::OFFICE_ART_CLIENT_TEXTBOX)? else {
            return Ok(None);
        };
        let data = find(shape, kind::OFFICE_ART_CLIENT_DATA)?.unwrap_or_default();
        let is_field = placement(data)?.is_some_and(is_field_placeholder);
        let mut texts = TextBodies::default();
        for record in records(textbox) {
            let record = record?;
            if record.kind == kind::OUTLINE_TEXT_REF_ATOM {
                let number = u32_at(record.body, 0).and_then(|at| usize::try_from(at).ok());
                let text = number.and_then(|number| self.outline.get_mut(number));
                return Ok(text.and_then(Option::take).filter(|_| !is_field));
            }
            texts.record(record)?;
        }
        if is_field {
            return Ok(None);
        }
        let mut texts = texts.finish();
        let mut text = (!texts.is_empty()).then(|| texts.swap_remove(0));
        if let Some(text) = &mut text
            && let Some(tag) = powerpoint_9_tag(data)?
            && let Some(numbering) = find(tag, kind::STYLE_TEXT_PROP_9_ATOM)?
        {
            text.numbering = numbering;
        }
        Ok(text)
    }

    pub(super) fn take_title(
        &mut self,
        context: &TextContext<'_>,
        budget: &mut Budget,
    ) -> Result<Option<Vec<Inline>>, Failure> {
        for (at, shape) in self.shapes.iter().enumerate() {
            if let Shape::Text(text) = shape
                && text.kind.is_title()
            {
                let title = context.title(text, budget)?;
                if !title.is_empty() {
                    self.shapes.remove(at);
                    return Ok(Some(title));
                }
            }
        }
        Ok(None)
    }

    pub(super) fn blocks(
        &self,
        context: &TextContext<'_>,
        budget: &mut Budget,
    ) -> Result<Vec<Block>, Failure> {
        let mut blocks = Kept::<Vec<_>>::default();
        for shape in self.shapes.iter() {
            match shape {
                Shape::Text(text) => {
                    append(&mut blocks, context.blocks(text, budget)?)?;
                }
                Shape::Table(cells) => blocks.extend(table(cells, context, budget)?),
            }
        }
        Ok(Kept::into_inner(blocks))
    }

    pub(super) fn retain_notes(&mut self) {
        const UNITS_PER_SHAPE: u64 = 300;
        if proceed(self.shapes.len() as u64 * UNITS_PER_SHAPE) {
            self.shapes
                .retain(|shape| matches!(shape, Shape::Text(text) if text.kind == TextKind::Notes));
        }
    }
}

fn placement(client_data: &[u8]) -> Result<Option<u8>, Failure> {
    let atom = find(client_data, kind::PLACEHOLDER_ATOM)?;
    Ok(atom.and_then(|atom| atom.get(4)).copied())
}

/// Whether the placeholder has the date, the number, the footer, or the
/// header that each slide of the presentation repeats.
fn is_field_placeholder(placement: u8) -> bool {
    matches!(placement, 0x07..=0x0A)
}

/// Whether the options of the first shape of a group, the shape of the
/// group itself, mark the group as a table.
fn is_table(group: &[u8]) -> Result<bool, Failure> {
    const TABLE_PROPERTIES: u16 = 0x039F;
    const IS_TABLE: u32 = 1;
    let path = [kind::OFFICE_ART_SHAPE, kind::OFFICE_ART_TERTIARY_OPTIONS];
    let Some(options) = find_path(group, &path)? else {
        return Ok(false);
    };
    let (options, _) = options.as_chunks::<6>();
    let mut options = fueled(options);
    let table = options.find(|option| u16_at(*option, 0) == Some(TABLE_PROPERTIES));
    Ok(table
        .and_then(|option| u32_at(option, 2))
        .is_some_and(|flags| flags & IS_TABLE != 0))
}

fn table(
    cells: &[TableCell<'_>],
    context: &TextContext<'_>,
    budget: &mut Budget,
) -> Result<Option<Block>, Failure> {
    /// In units of 1/576 inch.
    const EDGE_TOLERANCE: i32 = 4;
    let edges = |sides: fn(&TableCell<'_>) -> [i32; 2]| {
        Edges::new(cells.iter().flat_map(sides), EDGE_TOLERANCE)
    };
    let columns = edges(|cell| [cell.left, cell.right])?;
    let rows = edges(|cell| [cell.top, cell.bottom])?;
    let size = Size {
        rows: rows.tracks(),
        columns: columns.tracks(),
    };
    if size.rows == 0 || size.columns == 0 {
        return Ok(None);
    }
    let mut placed = Kept::<Vec<_>>::default();
    for cell in cells {
        check_fuel(0)?;
        let (row, column) = (rows.index(cell.top), columns.index(cell.left));
        let content = match &cell.text {
            Some(text) => cell_content(context.blocks(text, budget)?),
            None => Vec::new(),
        };
        let cell = Placed {
            row,
            column,
            row_span: rows.index(cell.bottom).saturating_sub(row),
            col_span: columns.index(cell.right).saturating_sub(column),
            content,
        };
        push(&mut placed, cell)?;
    }
    grid::table(size, HEADER_ROWS, placed, budget).map(Some)
}
