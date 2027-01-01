//! Tables from `<table>` parts.
//!
//! A table keeps its caption, its head, bodies and foot, and the
//! attributes of its rows and cells. A missing `</td>`, `</th>`, `</tr>`
//! or row group close tag closes at the next peer, and rows or cells
//! outside a row group go to an implicit body. Without `<thead>`, the
//! leading rows of `<th>` cells are the head. Content outside the cells
//! goes before the table, as HTML puts it.

use weavon_ast::SortCold as _;
use weavon_ast::source::{NodeRef, resolve};
use weavon_ast::{
    Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Row, Table, TableBody, TableFoot,
    TableHead,
};
use weavon_core::NodePath;

use super::blocks::BlockOut;
use super::parse::{Elem, Part};
use super::{CellRole, Converter, Element, Sequence, attribute, is_blank};
use crate::PdfResult;

/// The largest `colspan` of HTML.
const MAX_COL_SPAN: i64 = 1000;

/// The largest `rowspan` of HTML.
const MAX_ROW_SPAN: i64 = 65_534;

/// The keys of the HTML attributes that a table part keeps.
const PART_KEYS: [&str; 1] = ["style"];

#[derive(Default)]
struct Group {
    attr: Attr,
    rows: Vec<Line>,
    /// The group has no tag of its own.
    implicit: bool,
}

#[derive(Default)]
struct Line {
    attr: Attr,
    cells: Vec<Elem>,
}

#[derive(Default)]
struct Parts {
    caption: Option<Elem>,
    head: Option<Group>,
    bodies: Vec<Group>,
    foot: Option<Group>,
    /// Content outside the cells, which goes before the table.
    fostered: Vec<Part>,
}

/// Where a group goes in the table.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Head,
    Body,
    Foot,
}

impl Converter<'_> {
    #[inline(never)]
    pub(super) fn table(
        &mut self,
        sequence: &mut Sequence,
        elem: Elem,
        out: &mut BlockOut,
        depth: usize,
    ) -> PdfResult<()> {
        let attr = self.open_attr(sequence, &elem, &PART_KEYS);
        let mut parts = Parts::default();
        for part in elem.parts {
            self.table_part(sequence, part, &mut parts);
        }
        if parts.head.is_none() {
            infer_head(sequence, &mut parts);
        }
        let fostered = std::mem::take(&mut parts.fostered);
        self.block_parts(sequence, fostered, out, depth)?;
        self.flush_run(sequence, out, depth)?;
        let path = out.next();
        let cells = parts
            .head
            .iter()
            .chain(&parts.bodies)
            .chain(&parts.foot)
            .flat_map(|group| &group.rows)
            .map(|line| line.cells.len())
            .sum();
        self.add_cells(cells)?;
        let long = match parts.caption {
            Some(caption) => self.blocks_of(sequence, caption.parts, path.child(0), 0, depth)?,
            None => Vec::new(),
        };
        let mut builder = Builder {
            path: path.clone(),
            next_cell: 1,
            roles: Vec::with_capacity(cells),
            columns: 0,
            depth,
        };
        let head = match parts.head {
            Some(group) => {
                let (attr, rows) = self.group(sequence, group, Place::Head, &mut builder)?;
                TableHead { attr, rows }
            }
            None => TableHead::default(),
        };
        let mut bodies = Vec::with_capacity(parts.bodies.len());
        for group in parts.bodies {
            let (attr, rows) = self.group(sequence, group, Place::Body, &mut builder)?;
            bodies.push(TableBody {
                attr,
                row_head_columns: row_head_columns(&rows, &builder),
                head: Vec::new(),
                body: rows,
            });
        }
        let foot = match parts.foot {
            Some(group) => {
                let (attr, rows) = self.group(sequence, group, Place::Foot, &mut builder)?;
                TableFoot { attr, rows }
            }
            None => TableFoot::default(),
        };
        let columns = usize::try_from(builder.columns).unwrap_or(0);
        let table = Table {
            attr,
            caption: Caption { short: None, long },
            col_specs: vec![
                ColSpec {
                    align: Alignment::AlignDefault,
                    width: ColWidth::ColWidthDefault,
                };
                columns
            ],
            head,
            bodies,
            foot,
        };
        self.roles.push((path.clone(), builder.roles));
        self.origins
            .generated(path, sequence.original(elem.open.item));
        out.blocks.push(Block::Table(Box::new(table)));
        Ok(())
    }

    /// Sorts one part of a `<table>` into its caption, groups and rows.
    #[inline(never)]
    fn table_part(&mut self, sequence: &mut Sequence, part: Part, parts: &mut Parts) {
        let Part::Elem(elem) = part else {
            if !is_blank(sequence, &part) {
                parts.fostered.push(part);
            }
            return;
        };
        match elem.element {
            Element::Caption if parts.caption.is_none() => {
                self.mark_elem(sequence, &elem, true);
                parts.caption = Some(*elem);
            }
            Element::ColGroup | Element::Col => self.mark_columns(sequence, &elem),
            Element::THead if parts.head.is_none() => {
                parts.head = Some(self.row_group(sequence, *elem, &mut parts.fostered));
            }
            Element::TFoot if parts.foot.is_none() => {
                parts.foot = Some(self.row_group(sequence, *elem, &mut parts.fostered));
            }
            Element::THead | Element::TBody | Element::TFoot => {
                let group = self.row_group(sequence, *elem, &mut parts.fostered);
                parts.bodies.push(group);
            }
            Element::Tr | Element::Td | Element::Th => {
                if !parts.bodies.last().is_some_and(|group| group.implicit) {
                    parts.bodies.push(Group {
                        implicit: true,
                        ..Group::default()
                    });
                }
                if let Some(group) = parts.bodies.last_mut() {
                    self.group_part(sequence, Part::Elem(elem), group, &mut parts.fostered);
                }
            }
            _ => parts.fostered.push(Part::Elem(elem)),
        }
    }

    fn mark_columns(&mut self, sequence: &mut Sequence, elem: &Elem) {
        self.mark_elem(sequence, elem, true);
        for part in &elem.parts {
            if let Part::Elem(col) = part
                && col.element == Element::Col
            {
                self.mark_elem(sequence, col, true);
            }
        }
    }

    fn row_group(
        &mut self,
        sequence: &mut Sequence,
        elem: Elem,
        fostered: &mut Vec<Part>,
    ) -> Group {
        let mut group = Group {
            attr: self.open_attr(sequence, &elem, &PART_KEYS),
            ..Group::default()
        };
        for part in elem.parts {
            self.group_part(sequence, part, &mut group, fostered);
        }
        group
    }

    #[inline(never)]
    fn group_part(
        &mut self,
        sequence: &mut Sequence,
        part: Part,
        group: &mut Group,
        fostered: &mut Vec<Part>,
    ) {
        match part {
            Part::Elem(elem) if elem.element == Element::Tr => {
                let mut line = Line {
                    attr: self.open_attr(sequence, &elem, &PART_KEYS),
                    cells: Vec::new(),
                };
                for part in elem.parts {
                    match part {
                        Part::Elem(cell) if matches!(cell.element, Element::Td | Element::Th) => {
                            line.cells.push(*cell);
                        }
                        part if is_blank(sequence, &part) => {}
                        part => fostered.push(part),
                    }
                }
                group.rows.push(line);
            }
            Part::Elem(cell) if matches!(cell.element, Element::Td | Element::Th) => {
                if group.rows.last().is_none_or(|line| !line.attr.is_empty()) {
                    group.rows.push(Line::default());
                }
                if let Some(line) = group.rows.last_mut() {
                    line.cells.push(*cell);
                }
            }
            part if is_blank(sequence, &part) => {}
            part => fostered.push(part),
        }
    }

    fn group(
        &mut self,
        sequence: &mut Sequence,
        group: Group,
        place: Place,
        builder: &mut Builder,
    ) -> PdfResult<(Attr, Vec<Row>)> {
        let count = group.rows.len();
        let mut rows = Vec::with_capacity(count);
        for (index, line) in group.rows.into_iter().enumerate() {
            let remaining = i64::try_from(count - index).unwrap_or(1);
            let mixed = line.cells.iter().any(|cell| cell.element == Element::Td);
            let mut cells = Vec::with_capacity(line.cells.len());
            let mut width = 0i64;
            for cell in line.cells {
                let cell = self.cell(sequence, cell, place, mixed, remaining, builder)?;
                width = width.saturating_add(cell.col_span);
                cells.push(cell);
            }
            builder.columns = builder.columns.max(width.min(MAX_COL_SPAN));
            rows.push(Row {
                attr: line.attr,
                cells,
            });
        }
        Ok((group.attr, rows))
    }

    #[inline(never)]
    fn cell(
        &mut self,
        sequence: &mut Sequence,
        elem: Elem,
        place: Place,
        mixed: bool,
        remaining: i64,
        builder: &mut Builder,
    ) -> PdfResult<Cell> {
        let attr = self.open_attr(sequence, &elem, &PART_KEYS);
        let token = sequence.token(elem.open);
        let value = |name: &str| token.and_then(|token| attribute(token, name));
        let align = match value("align")
            .map(|a| a.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("left") => Alignment::AlignLeft,
            Some("right") => Alignment::AlignRight,
            Some("center") => Alignment::AlignCenter,
            _ => Alignment::AlignDefault,
        };
        let col_span = span(value("colspan")).clamp(1, MAX_COL_SPAN);
        let row_span = match span(value("rowspan")) {
            0 => remaining,
            rows => rows.clamp(1, MAX_ROW_SPAN.min(remaining)),
        };
        let scope = value("scope").map(|s| s.trim().to_ascii_lowercase());
        let role = match (elem.element, scope.as_deref()) {
            (Element::Td, _) => CellRole::Data,
            (_, Some("row" | "rowgroup")) => CellRole::RowHeader,
            (_, Some("col" | "colgroup")) => CellRole::ColumnHeader,
            _ if place != Place::Head && mixed => CellRole::RowHeader,
            _ => CellRole::ColumnHeader,
        };
        let path = builder.path.child(builder.next_cell);
        builder.next_cell = builder.next_cell.saturating_add(1);
        builder.roles.push(role);
        let content = self.blocks_of(sequence, elem.parts, path, 0, builder.depth)?;
        Ok(Cell {
            attr,
            align,
            row_span,
            col_span,
            content,
        })
    }
}

struct Builder {
    path: NodePath,
    next_cell: u32,
    roles: Vec<CellRole>,
    columns: i64,
    depth: usize,
}

/// Reads a `colspan` or `rowspan` value: digits, else 1.
fn span(value: Option<&str>) -> i64 {
    let digits = value.map(str::trim).unwrap_or_default();
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return 1;
    }
    digits.parse().unwrap_or(i64::MAX)
}

/// Moves the leading rows of `<th>` cells of the first body to the head.
#[inline(never)]
fn infer_head(sequence: &Sequence, parts: &mut Parts) {
    let Some(body) = parts.bodies.first_mut() else {
        return;
    };
    let all_th = |line: &Line| {
        !line.cells.is_empty()
            && line.cells.iter().all(|cell| {
                cell.element == Element::Th
                    && sequence
                        .token(cell.open)
                        .and_then(|token| attribute(token, "rowspan"))
                        .is_none()
            })
    };
    let count = body.rows.iter().take_while(|line| all_th(line)).count();
    if count == 0 || count == body.rows.len() {
        return;
    }
    let rows = body.rows.drain(..count).collect();
    parts.head = Some(Group {
        attr: Attr::default(),
        rows,
        implicit: true,
    });
}

/// Returns the width of the leading row header cells when each row of a
/// body has the same width of them, else 0.
fn row_head_columns(rows: &[Row], builder: &Builder) -> i64 {
    let first = builder
        .roles
        .len()
        .saturating_sub(rows.iter().map(|r| r.cells.len()).sum());
    let mut roles = builder.roles.get(first..).unwrap_or_default().iter();
    let mut common = None;
    for row in rows {
        let mut width = 0i64;
        let mut leading = true;
        for cell in &row.cells {
            let header = roles.next() == Some(&CellRole::RowHeader);
            leading &= header;
            if leading {
                width = width.saturating_add(cell.col_span);
            }
        }
        if *common.get_or_insert(width) != width {
            return 0;
        }
    }
    common.unwrap_or(0)
}

/// Returns the role of each HTML cell by the address of the cell in the
/// prepared tree, which no longer moves.
#[inline(never)]
pub(super) fn cell_addresses(
    blocks: &[Block],
    tables: Vec<(NodePath, Vec<CellRole>)>,
) -> Vec<(usize, CellRole)> {
    let mut roles = Vec::new();
    for (path, table_roles) in tables {
        let Some(NodeRef::Block(Block::Table(table))) = resolve(blocks, &path) else {
            continue;
        };
        let rows = table
            .head
            .rows
            .iter()
            .chain(
                table
                    .bodies
                    .iter()
                    .flat_map(|body| body.head.iter().chain(&body.body)),
            )
            .chain(&table.foot.rows);
        for (cell, role) in rows.flat_map(|row| &row.cells).zip(table_roles) {
            roles.push((std::ptr::from_ref(cell).addr(), role));
        }
    }
    roles.sort_cold_by_key(|&(k, _)| k);
    roles
}
