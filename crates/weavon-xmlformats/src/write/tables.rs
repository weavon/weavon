use crate::CrateResult as Result;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Alignment, Attr, Block, Cell, ColWidth, Row, Table};
use weavon_layout::{Doc, hcat, vcat};

use crate::table::align_name;

use super::{Dialect, Write, blocks_to_inlines, compact_tag, container, empty_tag, tagged};

impl Write<'_> {
    pub(super) fn table(&mut self, table: &Table, level: usize) -> Result<Doc> {
        let db = self.dialect.docbook();
        let jats = self.dialect.jats();
        // Pandoc writes these tables with one header row and one body, and with
        // the alignment of the columns.
        let simple = self.compat && !jats;
        let fb = self.fb();
        let cols = table.col_specs.len();
        let mut columns = Vec::new();
        let has_width = table
            .col_specs
            .iter()
            .any(|col| matches!(col.width, ColWidth::ColWidth(_)));
        if db || jats && has_width {
            for col in &table.col_specs {
                let mut attrs = String::new();
                if let ColWidth::ColWidth(width) = col.width {
                    let width = if db {
                        weavon_ast::join_text!((100.0 * width).trunc(), "*")
                    } else {
                        format!("{:.0}%", 100.0 * width)
                    };
                    self.push_attr(&mut attrs, if db { "colwidth" } else { "width" }, &width);
                }
                if db {
                    self.push_attr(&mut attrs, "align", alignment_or_left(col.align));
                }
                columns.push(empty_tag(if db { "colspec" } else { "col" }, &attrs));
            }
        }
        let mut parts = Vec::new();
        if db {
            parts.extend(columns);
        } else if !columns.is_empty() {
            parts.push(container("colgroup", "", vcat(columns)));
        }
        let headers = if simple { 1 } else { table.head.rows.len() };
        let mut head = self.rows(table, &table.head.rows, headers, 0, level)?;
        let mut body_rows = Vec::new();
        if simple && !head.is_empty() {
            body_rows = head.split_off(1);
            if cols == 0 || db && !table.head.rows.iter().take(1).any(has_content) {
                head.clear();
            }
        }
        if !head.is_empty() && (!jats || cols > 0 && has_cells(&table.head.rows)) {
            let head = self.lines(head);
            parts.push(if db || jats {
                container("thead", "", head)
            } else {
                head
            });
        }
        if jats && has_cells(&table.foot.rows) {
            let foot = self.rows(table, &table.foot.rows, 0, 0, level)?;
            parts.push(container("tfoot", "", vcat(foot)));
        }
        for body in &table.bodies {
            let rows: Vec<_> = body.head.iter().chain(&body.body).cloned().collect();
            let (headers, columns) = if simple {
                (0, 0)
            } else {
                (body.head.len(), body.row_head_columns)
            };
            let columns = usize::try_from(columns).unwrap_or_default();
            let content = self.rows(table, &rows, headers, columns, level)?;
            if simple {
                body_rows.extend(content);
                continue;
            }
            let content = self.lines(content);
            parts.push(if db || jats {
                container("tbody", "", content)
            } else {
                content
            });
        }
        if !jats && !table.foot.rows.is_empty() {
            let foot = self.rows(table, &table.foot.rows, 0, 0, level)?;
            if simple {
                body_rows.extend(foot);
            } else {
                let foot = self.lines(foot);
                parts.push(if db {
                    container("tfoot", "", foot)
                } else {
                    foot
                });
            }
        }
        if simple {
            let content = self.lines(body_rows);
            parts.push(if db {
                container("tbody", "", content)
            } else {
                content
            });
        }
        // The notes of the caption come after the notes of the cells.
        let caption = if db {
            let caption = blocks_to_inlines(&table.caption.long, self.depth);
            if caption.is_some_and(|text| text.is_empty()) {
                Doc::default()
            } else {
                tagged("title", "", self.caption(&table.caption.long)?)
            }
        } else if jats {
            if table.caption.long.is_empty() {
                Doc::default()
            } else {
                let caption =
                    self.jats_blocks(&table.caption.long, level, super::jats::is_paragraph)?;
                container("caption", "", caption)
            }
        } else if fb {
            let contents = self.caption(&table.caption.long)?;
            tagged("p", "", compact_tag("emphasis", "", contents))
        } else {
            Doc::default()
        };
        let mut attrs = if jats {
            self.table_attributes(&table.attr, |key| {
                weavon_ast::is_name!(
                    key,
                    "border"
                        | "cellpadding"
                        | "cellspacing"
                        | "content-type"
                        | "frame"
                        | "rules"
                        | "specific-use"
                        | "style"
                        | "summary"
                        | "width"
                )
            })
        } else {
            String::new()
        };
        if db {
            if !self.compat && !table.attr.classes.is_empty() {
                self.push_attr(&mut attrs, "class", &table.attr.classes.join(" "));
            }
            for (key, field) in [("role", "role"), ("custom-style", "tabstyle")] {
                if let Some(value) = table.attr.get(key).filter(|_| !self.compat) {
                    self.push_attr(&mut attrs, field, value);
                }
            }
            let group = container("tgroup", &self.attr("cols", &cols.to_string()), vcat(parts));
            Ok(container(
                if caption.is_empty() {
                    "informaltable"
                } else {
                    "table"
                },
                &attrs,
                vcat([caption, group]),
            ))
        } else if jats {
            Ok(container(
                "table-wrap",
                "",
                vcat([caption, container("table", &attrs, vcat(parts))]),
            ))
        } else if fb {
            Ok(compact_tag("table", &attrs, hcat(parts)) + caption)
        } else {
            Ok(container("table", &attrs, vcat(parts)))
        }
    }

    /// The attributes of a table, a row or a cell. `known` tells if JATS has
    /// the key. Pandoc writes no attributes in the other formats.
    fn table_attributes(&self, attr: &Attr, known: fn(&str) -> bool) -> String {
        if !self.dialect.jats() {
            return if self.compat {
                String::new()
            } else {
                self.id(&attr.id)
            };
        }
        let mut attrs = self.id(&attr.id);
        for (key, value) in &attr.attributes {
            if known(key) {
                self.push_attr(&mut attrs, key, value);
            }
        }
        attrs
    }

    fn rows(
        &mut self,
        table: &Table,
        rows: &[Row],
        header_rows: usize,
        head_cols: usize,
        level: usize,
    ) -> Result<Vec<Doc>> {
        let db = self.dialect.docbook();
        let jats = self.dialect.jats();
        let fb = self.fb();
        let cols = table.col_specs.len();
        let mut occupied = vec![0usize; cols];
        let mut docs = Vec::new();
        let empty = Cell::default();
        for (row_index, row) in rows.iter().enumerate() {
            let mut contents = Vec::new();
            let mut cells = row.cells.iter();
            let mut col = 0;
            let header = row_index < header_rows;
            while col < cols {
                if occupied.copy_at(col) > row_index {
                    if !jats {
                        contents.push(self.cell(
                            &empty,
                            table.col_specs.at(col).align,
                            header,
                            level,
                        )?);
                    }
                    col += 1;
                    continue;
                }
                let cell = cells.next().unwrap_or(&empty);
                let span = usize::try_from(cell.col_span.max(1))
                    .unwrap_or(usize::MAX)
                    .min(cols - col);
                let row_span = usize::try_from(cell.row_span.max(1))
                    .unwrap_or(usize::MAX)
                    .min(rows.len() - row_index);
                occupied
                    .get_mut(col..col + span)
                    .unwrap_or_default()
                    .fill(row_index + row_span);
                let rendered = self.cell(
                    cell,
                    table.col_specs.at(col).align,
                    header || col < head_cols,
                    level,
                )?;
                if jats
                    && !header
                    && head_cols > 0
                    && col == head_cols
                    && let Some(previous) = contents.last_mut()
                {
                    *previous = std::mem::take(previous) + rendered;
                } else {
                    contents.push(rendered);
                }
                if !jats {
                    for offset in 1..span {
                        contents.push(self.cell(
                            &empty,
                            table.col_specs.at(col + offset).align,
                            header,
                            level,
                        )?);
                    }
                }
                col += span;
            }
            let mut attrs = self.table_attributes(&row.attr, |key| {
                weavon_ast::is_name!(
                    key,
                    "align" | "char" | "charoff" | "content-type" | "style" | "valign"
                )
            });
            if self.dialect == Dialect::Tei && header {
                attrs.insert_str(0, " role=\"label\"");
            }
            let tag = if db || self.dialect == Dialect::Tei {
                "row"
            } else {
                "tr"
            };
            docs.push(if fb {
                compact_tag(tag, &attrs, hcat(contents))
            } else {
                container(tag, &attrs, vcat(contents))
            });
        }
        Ok(docs)
    }

    fn cell(&mut self, cell: &Cell, column: Alignment, head: bool, level: usize) -> Result<Doc> {
        let db = self.dialect.docbook();
        let jats = self.dialect.jats();
        let fb = self.fb();
        let mut attrs = String::new();
        let align = if cell.align == Alignment::AlignDefault || self.compat && !jats {
            column
        } else {
            cell.align
        };
        if jats && align != Alignment::AlignDefault {
            self.push_attr(&mut attrs, "align", align_name(align));
        } else if fb {
            self.push_attr(&mut attrs, "align", alignment_or_left(align));
        }
        if jats {
            for (key, span) in [("rowspan", cell.row_span), ("colspan", cell.col_span)] {
                if span > 1 {
                    self.push_attr(&mut attrs, key, &span.to_string());
                }
            }
        }
        attrs.push_str(&self.table_attributes(&cell.attr, |key| {
            weavon_ast::is_name!(
                key,
                "abbr"
                    | "align"
                    | "axis"
                    | "char"
                    | "charoff"
                    | "content-type"
                    | "headers"
                    | "scope"
                    | "style"
                    | "valign"
            )
        }));
        let tag = if db {
            "entry"
        } else if !fb && !jats {
            "cell"
        } else if head {
            "th"
        } else {
            "td"
        };
        let contents = if !db && !jats {
            self.blocks(&cell.content, level)?
        } else if let [Block::Plain(lines)] = cell.content.as_slice() {
            self.inlines_with_breaks(lines, true)?
        } else if jats {
            self.jats_blocks(&cell.content, level, |block| {
                matches!(
                    block,
                    Block::Plain(_)
                        | Block::Para(_)
                        | Block::BulletList(_)
                        | Block::OrderedList(..)
                        | Block::DefinitionList(_)
                        | Block::CodeBlock(_)
                        | Block::RawBlock(_)
                        | Block::HorizontalRule
                )
            })?
        } else {
            self.blocks(&cell.content, level)?
        };
        Ok(if db {
            container(tag, &attrs, contents)
        } else if fb {
            compact_tag(tag, &attrs, contents)
        } else {
            tagged(tag, &attrs, contents)
        })
    }
}

fn has_cells(rows: &[Row]) -> bool {
    rows.iter().any(|row| !row.cells.is_empty())
}

fn has_content(row: &Row) -> bool {
    row.cells.iter().any(|cell| !cell.content.is_empty())
}

fn alignment_or_left(alignment: Alignment) -> &'static str {
    if alignment == Alignment::AlignDefault {
        "left"
    } else {
        align_name(alignment)
    }
}
