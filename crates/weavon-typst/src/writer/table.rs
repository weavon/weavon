use super::*;
use weavon_ast::slicing::EditExt as _;

impl Renderer<'_> {
    pub(super) fn table(&mut self, out: &mut Page, table: &Table, depth: usize) -> Result<()> {
        let (params, rules) = properties(&table.attr, None, self.native);
        let figure = !table.attr.has_class("typst:no-figure");
        if figure {
            out.ascii("#figure(");
            out.cr();
            out.lead(Lead::Nest(2));
            out.parts(&["align(center)[", &rules, "#"]);
        } else if rules.is_empty() {
            out.ascii("#");
        } else {
            out.parts(&["#{", rules.trim_start_matches('#')]);
        }
        self.table_call(out, table, &params, depth)?;
        if figure {
            out.ascii("]");
            out.close();
            out.cr();
            let start = out.position();
            out.lead(Lead::Nest(2));
            out.lead(Lead::Text(", caption: ["));
            self.blocks(out, &table.caption.long, depth)?;
            if out.wrote_since(start) {
                if matches!(table.caption.long.last(), Some(Block::Para(_))) {
                    out.blankline();
                }
                out.ascii("]");
                out.close();
                out.cr();
                out.cr();
            }
            let kind = table.attr.get("typst:figure:kind").unwrap_or("table");
            out.parts(&["  , kind: ", kind, "\n  )"]);
        } else if !rules.is_empty() {
            out.ascii("}");
        }
        label_line(out, &label(&table.attr.id, true));
        Ok(())
    }

    fn table_call(
        &mut self,
        out: &mut Page,
        table: &Table,
        params: &[String],
        depth: usize,
    ) -> Result<()> {
        let columns = if table
            .col_specs
            .iter()
            .all(|col| col.width == ColWidth::ColWidthDefault)
        {
            table.col_specs.len().to_string()
        } else {
            let mut widths = table
                .col_specs
                .iter()
                .map(|col| match col.width {
                    ColWidth::ColWidthDefault => "auto".into(),
                    ColWidth::ColWidth(w) => weavon_data::concat2(
                        format!("{:.2}", w * 100.)
                            .trim_end_matches('0')
                            .trim_end_matches('.'),
                        "%",
                    ),
                })
                .collect::<Vec<_>>()
                .join(", ");
            if table.col_specs.len() == 1 {
                widths.push(',');
            }
            weavon_data::concat3("(", &widths, ")")
        };
        let align = table
            .col_specs
            .iter()
            .map(|col| alignment(col.align))
            .collect::<Vec<_>>()
            .join(",");
        out.ascii("table(");
        out.cr();
        out.lead(Lead::Nest(2));
        out.parts(&["columns: ", &columns, ","]);
        out.cr();
        out.parts(&["align: (", &align, ",),"]);
        for param in params {
            out.cr();
            out.parts(&[param, ","]);
        }
        if !table.head.rows.is_empty() {
            out.cr();
            self.group(out, "table.header(", &table.head.rows, depth)?;
            hline(out);
        }
        for body in &table.bodies {
            if !body.head.is_empty() {
                out.cr();
                self.rows(out, &body.head, depth)?;
                hline(out);
            }
            if !body.body.is_empty() {
                out.cr();
                self.rows(out, &body.body, depth)?;
            }
        }
        if !table.foot.rows.is_empty() {
            hline(out);
            out.cr();
            self.group(out, "table.footer(", &table.foot.rows, depth)?;
        }
        out.close();
        out.cr();
        out.ascii(")");
        Ok(())
    }

    fn group(&mut self, out: &mut Page, open: &str, rows: &[Row], depth: usize) -> Result<()> {
        out.ascii(open);
        let start = out.position();
        out.lead(Lead::Nest(2));
        self.rows(out, rows, depth)?;
        if out.wrote_since(start) {
            out.close();
        }
        out.ascii("),");
        Ok(())
    }

    fn rows(&mut self, out: &mut Page, rows: &[Row], depth: usize) -> Result<()> {
        for (r, row) in rows.iter().enumerate() {
            if r != 0 {
                out.cr();
            }
            for (c, cell) in row.cells.iter().enumerate() {
                if c != 0 {
                    out.ascii(" ");
                }
                let (mut args, rules) = properties(&cell.attr, cell.attr.get("lang"), self.native);
                if cell.col_span > 1 {
                    args.insert_at(0, weavon_data::prefix_i64("colspan: ", cell.col_span));
                }
                if cell.row_span > 1 {
                    args.insert_at(0, weavon_data::prefix_i64("rowspan: ", cell.row_span));
                }
                if cell.align != Alignment::AlignDefault {
                    let align = alignment(cell.align);
                    if let Some(arg) = args.iter_mut().find(|arg| arg.starts_with("align: ")) {
                        arg.push_str(&weavon_data::concat2(" + ", align));
                    } else {
                        args.push(weavon_data::concat2("align: ", align));
                    }
                }
                if args.is_empty() {
                    out.ascii("[");
                } else {
                    out.parts(&["table.cell(", &args.join(", "), ")["]);
                }
                out.text(&rules);
                let start = out.position();
                if !rules.is_empty() {
                    out.lead(Lead::Line);
                }
                if let [Block::Plain(xs)] = cell.content.as_slice() {
                    self.inlines(out, xs, depth)?;
                } else {
                    self.cell_blocks(out, &cell.content, depth)?;
                }
                out.wrote_since(start);
                out.ascii("],");
            }
        }
        Ok(())
    }
}

fn hline(out: &mut Page) {
    out.cr();
    out.ascii("table.hline(),");
}

fn alignment(align: Alignment) -> &'static str {
    match align {
        Alignment::AlignDefault => "auto",
        Alignment::AlignLeft => "left",
        Alignment::AlignRight => "right",
        Alignment::AlignCenter => "center",
    }
}
