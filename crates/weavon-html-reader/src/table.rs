//! Tables. The grammar was found with <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> as a black box.
//! Cold grid construction and normalization live in `weavon-html-reader-cold::table`.

use weavon_ast::slicing::EditExt as _;
use weavon_ast::walk::query_inlines;
use weavon_ast::{
    Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Inline, Row, Table, TableBody,
    TableFoot, TableHead,
};
use weavon_core::Extension;
pub(crate) use weavon_html_reader_cold::table::CellBudget;
use weavon_html_reader_cold::table::{
    ReadCell, ReadRow, TableBuildError, Width, build, build_cell, parse_col_width,
};

use crate::parse::{Node, Parse, Parser, Stop};
use crate::tag::Tag;
use crate::text::{CleanAttrs, attribute, to_attr, to_attr_excluding};

#[inline(always)]
fn open_attr(parser: &Parser<'_>) -> Attr {
    match parser.peek() {
        Some(Node::Open(_, attr_range)) if !attr_range.is_empty() => {
            to_attr(&parser.clean_attrs(attr_range))
        }
        _ => Attr::default(),
    }
}

/// Moves over white space and comments between the parts of a table.
#[inline]
fn skip_blank(parser: &mut Parser<'_>) {
    parser.skip_blank_and_comments();
}

/// Cap on per-row `Vec::with_capacity` hints so ragged tables cannot reserve
/// quadratic memory before the cell budget fires.
const MAX_ROW_COL_HINT: usize = 32;

#[derive(Clone, Copy, Default)]
struct CellKind {
    is_header: bool,
    spans_to_group_end: bool,
}

#[derive(Default)]
struct Section {
    attr: Attr,
    rows: Vec<Row>,
    kinds: Vec<CellKind>,
    has_spans: bool,
}

impl Section {
    fn into_read_rows(self) -> (Attr, Vec<ReadRow>) {
        let mut kinds = self.kinds.into_iter();
        let mut read = |cell: Cell| {
            let kind = kinds.next().unwrap_or_default();
            ReadCell {
                is_header: kind.is_header,
                spans_to_group_end: kind.spans_to_group_end,
                cell,
            }
        };
        let rows = self.rows.into_iter();
        let rows = rows.map(|row| (row.attr, row.cells.into_iter().map(&mut read).collect()));
        (self.attr, rows.collect())
    }

    fn into_grid_body(mut self, cols: usize) -> TableBody {
        let mut body = TableBody {
            attr: self.attr,
            row_head_columns: 0,
            head: Vec::new(),
            body: Vec::new(),
        };
        if self.kinds.iter().any(|kind| kind.is_header) {
            // The first rows with only header cells are the head of the body.
            // The other rows have header columns when they agree on the count.
            let headers = |row: &[CellKind]| row.iter().take_while(|kind| kind.is_header).count();
            let mut counts = self.kinds.chunks(cols).map(headers).peekable();
            let mut head_rows = 0;
            while counts.next_if_eq(&cols).is_some() {
                head_rows += 1;
            }
            let count = counts.next().unwrap_or(0);
            if counts.all(|other| other == count) {
                body.row_head_columns = i64::try_from(count).unwrap_or(0);
            }
            let rows = self.rows.split_from(head_rows);
            body.head = std::mem::replace(&mut self.rows, rows);
        }
        body.body = self.rows;
        body
    }
}

/// Reads the `table` element at the current token.
pub(crate) fn table(parser: &mut Parser<'_>, out: &mut Vec<Block>) -> Parse<()> {
    let attr = open_attr(parser);
    let track_order = parser.native && parser.has(Extension::RawHtml);
    let ord = if track_order {
        let ord = parser.table_count;
        parser.table_count += 1;
        ord
    } else {
        0
    };
    parser.nested(|parser| {
        parser.advance();
        skip_blank(parser);
        let caption = if parser.at_open(Tag::Caption) {
            parser.blocks_in()?
        } else {
            Vec::new()
        };
        skip_blank(parser);
        let widths = columns(parser)?;
        skip_blank(parser);
        let mut head = Section::default();
        let mut pending: Option<Section> = None;
        if parser.at_open(Tag::Thead) {
            head = section(parser)?;
        } else if parser.at_open(Tag::Tr) {
            let mut first = Section::default();
            row(parser, &mut first)?;
            if first.kinds.iter().any(|kind| !kind.is_header) {
                pending = Some(first);
            } else if !first.kinds.is_empty() {
                head = first;
            }
        }
        skip_blank(parser);
        let mut foot: Option<Section> = None;
        if pending.is_none() && parser.at_open(Tag::Tfoot) {
            foot = Some(section(parser)?);
            skip_blank(parser);
        }
        let foot_before_bodies = foot.is_some();
        let mut bodies: Vec<Section> = Vec::with_capacity(1);
        loop {
            parser.step()?;
            if pending.is_none() && parser.at_open(Tag::Tbody) {
                bodies.push(section(parser)?);
            } else if pending.is_some() || parser.at_open(Tag::Tr) {
                let mut body = pending.take().unwrap_or_default();
                skip_blank(parser);
                while parser.at_open(Tag::Tr) {
                    row(parser, &mut body)?;
                    skip_blank(parser);
                }
                bodies.push(body);
                // Rows without an open `tbody` tag can end with its close tag.
                if parser.at_close(Tag::Tbody) {
                    parser.advance();
                }
            } else {
                break;
            }
            skip_blank(parser);
        }
        if parser.at_open(Tag::Tfoot) {
            if foot.is_some() {
                let saved = parser.order_mark();
                let res = section(parser);
                parser.restore_order_mark(saved);
                let _ = res?;
            } else {
                foot = Some(section(parser)?);
            }
            skip_blank(parser);
        }
        // A table needs its close tag.
        if parser.at_close(Tag::Table) {
            parser.advance();
        } else {
            return Err(Stop::Fail);
        }
        let foot = foot.unwrap_or_default();
        let record_foot_first =
            track_order && foot_before_bodies && !foot.rows.is_empty() && !bodies.is_empty();
        let table = if let Some(cols) = grid_columns(&widths, &head, &bodies, &foot) {
            if !parser.cell_budget.take(cols) {
                return Err(Stop::TooLarge);
            }
            grid_table(attr, caption, cols, head, bodies, foot)
        } else {
            build(
                attr,
                caption,
                &widths,
                head.into_read_rows(),
                bodies.into_iter().map(Section::into_read_rows).collect(),
                foot.into_read_rows(),
                &mut parser.cell_budget,
            )
            .map_err(|err| match err {
                TableBuildError::Empty => Stop::Fail,
                TableBuildError::TooLarge => Stop::TooLarge,
            })?
        };
        if record_foot_first {
            parser.reordered_tables.push(ord);
        }
        out.push(Block::Table(Box::new(table)));
        Ok(())
    })
}

fn all_rows<'t>(
    head: &'t Section,
    bodies: &'t [Section],
    foot: &'t Section,
) -> impl Iterator<Item = &'t Row> {
    let sections = std::iter::once(head).chain(bodies).chain([foot]);
    sections.flat_map(|section| &section.rows)
}

fn grid_columns(
    widths: &[Width],
    head: &Section,
    bodies: &[Section],
    foot: &Section,
) -> Option<usize> {
    let has_spans = head.has_spans || foot.has_spans || bodies.iter().any(|body| body.has_spans);
    if !widths.is_empty() || has_spans {
        return None;
    }
    let mut lengths = all_rows(head, bodies, foot).map(|row| row.cells.len());
    let cols = lengths.next().filter(|&cols| cols > 0)?;
    lengths.all(|len| len == cols).then_some(cols)
}

fn is_simple_cell(cell: &Cell) -> bool {
    match cell.content.as_slice() {
        [] => true,
        [block @ (Block::Plain(inlines) | Block::Para(inlines))] => {
            let is_text = |inline: &Inline| {
                matches!(inline, Inline::Str(_) | Inline::Space | Inline::SoftBreak)
            };
            let mut has_break = false;
            if !inlines.iter().all(is_text) {
                query_inlines(block, |inline| has_break |= *inline == Inline::LineBreak);
            }
            !has_break
        }
        _ => false,
    }
}

fn grid_table(
    attr: Attr,
    caption: Vec<Block>,
    cols: usize,
    head: Section,
    bodies: Vec<Section>,
    foot: Section,
) -> Table {
    let is_simple = all_rows(&head, &bodies, &foot).all(|row| row.cells.iter().all(is_simple_cell));
    let width = if is_simple {
        ColWidth::ColWidthDefault
    } else {
        ColWidth::ColWidth(1.0 / cols as f64)
    };
    // The alignment of a column is the alignment of its cell in the first body row.
    let first = bodies.iter().flat_map(|body| &body.rows).next();
    let col_specs = (0..cols).map(|index| ColSpec {
        align: first
            .and_then(|row| row.cells.get(index))
            .map_or(Alignment::AlignDefault, |cell| cell.align),
        width,
    });
    Table {
        attr,
        caption: Caption {
            short: None,
            long: caption,
        },
        col_specs: col_specs.collect(),
        head: TableHead {
            attr: head.attr,
            rows: head.rows,
        },
        bodies: bodies
            .into_iter()
            .map(|body| body.into_grid_body(cols))
            .collect(),
        foot: TableFoot {
            attr: foot.attr,
            rows: foot.rows,
        },
    }
}

#[cold]
fn columns(parser: &mut Parser<'_>) -> Parse<Vec<Width>> {
    let mut widths = Vec::new();
    if parser.at_open(Tag::Colgroup) {
        while parser.at_open(Tag::Colgroup) {
            parser.step()?;
            let group = parser.element();
            parser.advance();
            loop {
                skip_blank(parser);
                if parser.ends(group) {
                    break;
                }
                if !parser.at_open(Tag::Col) {
                    return Err(Stop::Fail);
                }
                column(parser, &mut widths);
            }
            skip_blank(parser);
        }
    } else {
        while parser.at_open(Tag::Col) {
            parser.step()?;
            column(parser, &mut widths);
            skip_blank(parser);
        }
    }
    Ok(widths)
}

#[cold]
fn column(parser: &mut Parser<'_>, widths: &mut Vec<Width>) {
    let clean = match parser.peek() {
        Some(Node::Open(_, attr_range)) => parser.clean_attrs(attr_range),
        _ => CleanAttrs::new(),
    };
    parser.advance();
    if parser.at_close(Tag::Col) {
        parser.advance();
    }
    widths.push(parse_col_width(
        attribute(&clean, "width"),
        attribute(&clean, "style"),
    ));
}

/// Reads `thead`, `tbody` or `tfoot`: the attributes and the rows.
fn section(parser: &mut Parser<'_>) -> Parse<Section> {
    let mut section = Section {
        attr: open_attr(parser),
        ..Section::default()
    };
    let element = parser.element();
    parser.nested(|parser| {
        parser.advance();
        loop {
            parser.step()?;
            skip_blank(parser);
            if parser.at_open(Tag::Tr) {
                row(parser, &mut section)?;
            } else if parser.ends(element) {
                return Ok(section);
            } else {
                return Err(Stop::Fail);
            }
        }
    })
}

fn row(parser: &mut Parser<'_>, section: &mut Section) -> Parse<()> {
    let attr = open_attr(parser);
    let element = parser.element();
    let hint = section.rows.last().map_or(4, |row| row.cells.len());
    let hint = hint.min(MAX_ROW_COL_HINT);
    let mut cells = Vec::with_capacity(hint);
    section.kinds.reserve(hint);
    parser.nested(|parser| {
        parser.advance();
        loop {
            parser.step()?;
            skip_blank(parser);
            let Some(Node::Open(tag @ (Tag::Td | Tag::Th), attr_range)) = parser.peek() else {
                return if parser.ends(element) {
                    Ok(())
                } else {
                    Err(Stop::Fail)
                };
            };
            let cell = if let Some(align) = parser.simple_cell_alignment(attr_range) {
                Cell {
                    attr: Attr::default(),
                    align,
                    row_span: 1,
                    col_span: 1,
                    content: match parser.try_plain_cell_content()? {
                        Some(content) => content,
                        None => parser.blocks_in()?,
                    },
                }
            } else {
                let clean = parser.clean_attrs(attr_range);
                let content = parser.blocks_in()?;
                let attr = to_attr_excluding(&clean, &["align", "rowspan", "colspan"]);
                build_cell(&clean, attr, content)
            };
            section.has_spans |= (cell.row_span, cell.col_span) != (1, 1);
            section.kinds.push(CellKind {
                is_header: tag == Tag::Th,
                spans_to_group_end: cell.row_span == 0,
            });
            cells.push(cell);
        }
    })?;
    section.rows.push(Row { attr, cells });
    Ok(())
}
