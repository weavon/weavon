use weavon_ast::{Alignment, Cell, ColWidth, Row};

use super::*;

impl Renderer<'_> {
    pub(super) fn table(&mut self, table: &Table) -> Doc {
        let title = self.caption_content(&table.caption.long);
        let name = &table.attr.id;
        let reference = if name.is_empty() {
            Doc::default()
        } else {
            pattern(",reference={{}}", [text(reference(name))])
        };
        let place = if title.is_empty() {
            text("location=none")
        } else {
            pattern("title={{}}", [title])
        };
        let mut body = Doc::default();
        let rows = if self.options.extensions.contains(Extension::Ntb) {
            let mut columns = Doc::default();
            for (index, spec) in table.col_specs.iter().enumerate() {
                if let Some(align) = table_alignment(spec.align) {
                    columns += pattern(
                        "\\setupTABLE[column][{}][align={}]\n",
                        [text(weavon_data::usize_str(index + 1)), text(align)],
                    );
                }
            }
            let head = self.natural_rows(&table.head.rows, true);
            for part in &table.bodies {
                body += self.natural_rows(&part.head, true);
                body += self.natural_rows(&part.body, false);
            }
            let foot = self.natural_rows(&table.foot.rows, false);
            pattern(
                "{}\\bTABLE\n\\bTABLEhead\n{}\\eTABLEhead\n\\bTABLEbody\n{}\\eTABLEbody\n\\bTABLEfoot\n{}\\eTABLEfoot\n\\eTABLE\n",
                [columns, head, body, foot],
            )
        } else {
            body += self.row_group("head", &table.head.rows, table);
            for part in &table.bodies {
                if !part.head.is_empty() {
                    body += self.row_group("body", &part.head, table);
                }
                body += self.row_group("body", &part.body, table);
            }
            body += self.row_group("foot", &table.foot.rows, table);
            pattern("\\startxtable\n{}\\stopxtable\n", [body])
        };
        pattern(
            "\\startplacetable[{}{}]\n{}\\stopplacetable\n\n",
            [place, reference, rows],
        )
    }

    pub(super) fn caption_content(&mut self, blocks: &[Block]) -> Doc {
        match blocks {
            [Block::Plain(items)] => self.tagged(items),
            _ => chomp(self.blocks(blocks)),
        }
    }

    fn tagged(&mut self, items: &[Inline]) -> Doc {
        let body = self.inlines(items);
        if self.options.extensions.contains(Extension::Tagging) {
            pattern("\\bpar{}{}\\epar{}", [text("{}"), body, text("{}")])
        } else {
            body
        }
    }

    fn table_content(&mut self, blocks: &[Block]) -> Doc {
        hcat(blocks.iter().map(|block| match block {
            Block::Plain(items) => self.tagged(items),
            Block::Para(items) => self.tagged(items) + blankline(),
            _ => self.block(block),
        }))
    }

    fn natural_rows(&mut self, rows: &[Row], header: bool) -> Doc {
        let tag = if header { "TH" } else { "TD" };
        hcat(rows.iter().map(|row| {
            let cells = hcat(row.cells.iter().map(|cell| {
                let mut props = Vec::new();
                if cell.col_span != 1 {
                    props.push(weavon_data::prefix_i64("nx=", cell.col_span));
                }
                if cell.row_span != 1 {
                    props.push(weavon_data::prefix_i64("ny=", cell.row_span));
                }
                if let Some(align) = table_alignment(cell.align) {
                    props.push(weavon_data::concat2("align=", align));
                }
                let content = self.table_content(&cell.content);
                pattern(
                    "\\b{}{} {}\\e{}\n",
                    [text(tag), properties(&props), content, text(tag)],
                )
            }));
            pattern("\\bTR\n{}\\eTR\n", [cells])
        }))
    }

    fn row_group(&mut self, name: &str, rows: &[Row], table: &Table) -> Doc {
        let mut out = Doc::default();
        let mut occupancy = vec![0; table.col_specs.len()];
        for (index, row) in rows.iter().enumerate() {
            let mut cells = Doc::default();
            let mut column = 0;
            for cell in &row.cells {
                while occupancy.get(column).is_some_and(|&end| end > index) {
                    column += 1;
                }
                let end = column.saturating_add(cell.col_span.max(1) as usize);
                let clipped = end.min(occupancy.len());
                let specs = if column < clipped {
                    occupancy
                        .get_mut(column..clipped)
                        .unwrap_or_default()
                        .fill(index.saturating_add(cell.row_span.max(1) as usize));
                    table.col_specs.get(column..clipped).unwrap_or_default()
                } else {
                    &[]
                };
                cells += self.cell(cell, specs);
                column = end;
            }
            out += pattern(
                if index + 1 == rows.len() {
                    "\\startxrowgroup[lastrow]\n\\startxrow\n{}\\stopxrow\n\\stopxrowgroup\n"
                } else {
                    "\\startxrow\n{}\\stopxrow\n"
                },
                [cells],
            );
        }
        pattern(
            "\\startxtable{}[{}]\n{}\\stopxtable{}\n",
            [text(name), text(name), out, text(name)],
        )
    }

    fn cell(&mut self, cell: &Cell, specs: &[weavon_ast::ColSpec]) -> Doc {
        let mut props = Vec::new();
        let alignment = if cell.align == Alignment::AlignDefault {
            specs
                .first()
                .map_or(Alignment::AlignDefault, |spec| spec.align)
        } else {
            cell.align
        };
        if let Some(align) = table_alignment(alignment) {
            props.push(weavon_data::concat2("align=", align));
        }
        let mut widths = specs
            .iter()
            .filter_map(|spec| match spec.width {
                ColWidth::ColWidth(width) => Some(width),
                ColWidth::ColWidthDefault => None,
            })
            .peekable();
        if widths.peek().is_some() {
            let width: f64 = widths.sum();
            props.push(format!("width={{{width:.2}\\textwidth}}"));
        }
        if cell.col_span != 1 {
            props.push(weavon_data::prefix_i64("nc=", cell.col_span));
        }
        if cell.row_span != 1 {
            props.push(weavon_data::prefix_i64("nr=", cell.row_span));
        }
        let body = self.table_content(&cell.content);
        pattern(
            "\\startxcell{}{}{} \\stopxcell\n",
            [properties(&props), space(), body],
        )
    }
}

fn properties(props: &[String]) -> Doc {
    if props.is_empty() {
        Doc::default()
    } else {
        pattern("[{}]", [text(props.join(","))])
    }
}

fn table_alignment(alignment: Alignment) -> Option<&'static str> {
    match alignment {
        Alignment::AlignLeft => Some("right"),
        Alignment::AlignRight => Some("left"),
        Alignment::AlignCenter => Some("middle"),
        Alignment::AlignDefault => None,
    }
}
