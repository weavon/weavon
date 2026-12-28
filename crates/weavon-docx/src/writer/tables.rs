use weavon_ast::slicing::SliceExt as _;

use crate::Result;
use weavon_ast::{Alignment, Attr, Block, Caption, ColWidth, Inline, Row, Table, Target};
use weavon_core::shared::stringify_blocks;
use weavon_core::{CaptionPosition, Error, Extension, Term};

use super::Renderer;
use super::blocks::{Flow, Justifications};
use super::inlines::Piece;
use super::styles::Kind;
use super::xml::{Arg, Xml, block_bookmark_end, bookmark_end};

#[derive(Clone, Copy, Default)]
struct Span {
    end: usize,
    cols: usize,
}

#[derive(Clone, Copy)]
struct RowSpec<'r> {
    row: &'r Row,
    header: bool,
    row_head: usize,
    row_index: usize,
    section_end: usize,
    all_rows: &'r [(&'r Row, bool, usize, usize)],
}

impl Renderer<'_> {
    pub(super) fn table(
        &mut self,
        out: &mut Xml,
        table: &Table,
        flow: Flow<'_>,
        depth: usize,
    ) -> Result<()> {
        let cols = table.col_specs.len();
        let num_rows = super::limits::row_count(table);
        self.charge_cells(num_rows, cols)?;
        self.table_count += 1;
        let above = self.options.table_caption_position == CaptionPosition::CaptionAbove;
        let bookmark = self.block_bookmark(out, &table.attr.id);
        let table_bidi = self.native && table.attr.get("dir").map_or(flow.bidi, |dir| dir == "rtl");
        let table_flow = if self.native && table.attr.get("dir").is_some() {
            Flow {
                bidi: table_bidi,
                run: flow.run.with_container_attr(&table.attr),
                ..flow
            }
        } else {
            flow
        };
        if above {
            self.caption(
                out,
                &table.attr,
                &table.caption,
                false,
                table_flow,
                depth + 1,
            )?;
        }
        if let Some(tbl) = self.table_element(table, num_rows, table_bidi, table_flow, depth)? {
            out.append(tbl);
        }
        if !above {
            self.caption(
                out,
                &table.attr,
                &table.caption,
                false,
                table_flow,
                depth + 1,
            )?;
        }
        block_bookmark_end(out, bookmark);
        self.first = true;
        Ok(())
    }

    fn table_element(
        &mut self,
        table: &Table,
        num_rows: usize,
        table_bidi: bool,
        table_flow: Flow<'_>,
        depth: usize,
    ) -> Result<Option<Xml>> {
        let cols = table.col_specs.len();
        // Pandoc writes a table with no row or no column, so compat mode keeps it.
        if self.native && (cols == 0 || num_rows == 0) {
            return Ok(None);
        }
        let fixed = table
            .col_specs
            .iter()
            .any(|spec| matches!(spec.width, ColWidth::ColWidth(_)));
        // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> gives all columns the same width when one width is 0
        // or missing. A negative or infinite width counts as 0 here: Pandoc
        // writes a negative width, which Word cannot read.
        let equal = !self.native
            && table.col_specs.iter().any(|spec| {
                !matches!(
                    spec.width,
                    ColWidth::ColWidth(width)
                        if width.is_finite() && width > 0.0 && (width * 7920.0).is_finite()
                )
            });
        // Native mode takes a missing `custom-style` from the metadata field
        // `default-table-style`.
        let style = table
            .attr
            .get("custom-style")
            .or(self.collab.table_style.as_deref())
            .map(str::to_owned)
            .map(|name| self.styles.custom(Kind::Table, &name, &self.budget))
            .transpose()?;
        let mut tbl = self.budget.xml();
        tbl.raw(r#"<w:tbl><w:tblPr><w:tblStyle w:val=""#);
        tbl.escaped(
            style
                .as_deref()
                .unwrap_or_else(|| self.styles.id(Kind::Table, "Table")),
        );
        tbl.raw("\" />");
        if table_bidi {
            tbl.raw("<w:bidiVisual />");
        }
        if fixed && !equal {
            let total: f64 = table
                .col_specs
                .iter()
                .filter_map(|spec| match spec.width {
                    ColWidth::ColWidth(width)
                        if width.is_finite() && width >= 0.0 && (width * 7920.0).is_finite() =>
                    {
                        Some(width)
                    }
                    _ => None,
                })
                .sum();
            tbl.fill(
                "<w:tblW w:type=\"pct\" w:w=\"\0\" />",
                &[Arg::I64((total * 5000.0).round_ties_even() as i64)],
            );
        } else if cols == 0 && !fixed {
            tbl.raw(r#"<w:tblW w:type="pct" w:w="0" />"#);
        } else {
            tbl.raw(r#"<w:tblW w:type="auto" w:w="0" />"#);
        }
        if !self.native && table_flow.level > 0 {
            tbl.fill(
                "<w:jc w:val=\"left\" /><w:tblInd w:w=\"\0\" w:type=\"dxa\" />",
                &[Arg::U64((720 * table_flow.level) as u64)],
            );
        }
        if fixed {
            tbl.raw(r#"<w:tblLayout w:type="fixed" />"#);
        }
        let first_row = u8::from(!table.head.rows.is_empty());
        let first_col = u8::from(table.bodies.iter().any(|body| body.row_head_columns > 0));
        let look = first_row * 0x20 + first_col * 0x80;
        let mut look_hex = String::with_capacity(4);
        weavon_data::push_hex(&mut look_hex, u64::from(look), 4, true);
        tbl.fill_cold(
            crate::cold::TBL_LOOK,
            &[
                Arg::U64(u64::from(first_row)),
                Arg::U64(u64::from(first_col)),
                Arg::Raw(&look_hex),
            ],
        );
        if !table.caption.long.is_empty() {
            tbl.raw(r#"<w:tblCaption w:val=""#);
            tbl.escaped(&stringify_blocks(&table.caption.long));
            tbl.raw("\" />");
        }
        if cols == 0 {
            tbl.raw("</w:tblPr><w:tblGrid /></w:tbl>");
            return Ok(Some(tbl));
        }
        tbl.raw("</w:tblPr><w:tblGrid>");
        for column in &table.col_specs {
            let width = if self.native {
                let fraction = match column.width {
                    ColWidth::ColWidth(width) if width.is_finite() && width >= 0.0 => {
                        width.min(1.0)
                    }
                    _ => 1.0 / cols as f64,
                };
                (fraction * self.width as f64).round()
            } else {
                let fraction = match column.width {
                    ColWidth::ColWidth(width) if !equal => width,
                    _ => 1.0 / cols as f64,
                };
                pandoc_grid_width(fraction)
            };
            tbl.fill("<w:gridCol w:w=\"\0\" />", &[Arg::I64(width as i64)]);
        }
        tbl.raw("</w:tblGrid>");
        let mut all_rows: Vec<(&Row, bool, usize, usize)> = Vec::with_capacity(num_rows);
        for (rows, header, row_head) in std::iter::once((table.head.rows.as_slice(), true, 0))
            .chain(table.bodies.iter().flat_map(|body| {
                let row_head = span_width(body.row_head_columns, cols, 0);
                [
                    (body.head.as_slice(), false, 0),
                    (body.body.as_slice(), false, row_head),
                ]
            }))
            .chain(std::iter::once((table.foot.rows.as_slice(), false, 0)))
        {
            let section_end = all_rows.len() + rows.len();
            for row in rows {
                all_rows.push((row, header, row_head, section_end));
            }
        }

        let mut active = vec![Span::default(); cols];
        for (row_index, &(row, header, row_head, section_end)) in all_rows.iter().enumerate() {
            let spec = RowSpec {
                row,
                header,
                row_head,
                row_index,
                section_end,
                all_rows: &all_rows,
            };
            self.table_row(&mut tbl, table, spec, &mut active, table_flow, depth + 1)?;
        }
        tbl.raw("</w:tbl>");
        Ok(Some(tbl))
    }

    fn charge_cells(&mut self, rows: usize, cols: usize) -> Result<()> {
        let cells = rows
            .checked_mul(cols)
            .and_then(|cells| cells.checked_add(cols))
            .and_then(|cells| cells.checked_add(self.table_cells))
            .filter(|cells| *cells <= self.context.limits.max_table_cells)
            .ok_or_else(table_limit)?;
        self.table_cells = cells;
        Ok(())
    }

    fn table_row(
        &mut self,
        out: &mut Xml,
        table: &Table,
        spec: RowSpec<'_>,
        active: &mut [Span],
        flow: Flow<'_>,
        depth: usize,
    ) -> Result<()> {
        let RowSpec { row, header, .. } = spec;
        out.raw("<w:tr>");
        let row_change = (!self.has_change())
            .then(|| self.enter_change(Some(&row.attr)))
            .flatten();
        self.write_tr_pr(out, header, row);
        let result = self.table_row_cells(out, table, spec, active, flow, depth);
        self.leave_change(row_change);
        result?;
        out.raw("</w:tr>");
        Ok(())
    }

    fn table_row_cells(
        &mut self,
        out: &mut Xml,
        table: &Table,
        spec: RowSpec<'_>,
        active: &mut [Span],
        flow: Flow<'_>,
        depth: usize,
    ) -> Result<()> {
        let RowSpec {
            row,
            row_head,
            row_index,
            ..
        } = spec;
        let mut column = 0;
        let mut cells = row.cells.iter();
        while column < active.len() {
            let span = active[column];
            if span.end > row_index {
                open_cell(out, span.cols, Some("continue"));
                out.raw("<w:p><w:pPr /></w:p></w:tc>");
                column += span.cols;
                continue;
            }
            let align = table.col_specs.at(column).align;
            let mut cell_flow = Flow {
                plain_is_compact: true,
                alignment: alignment(align),
                run: flow.run,
                bidi: flow.bidi,
                ..Flow::default()
            };
            if let Some(cell) = cells.next() {
                let end = if column < row_head {
                    row_head
                } else {
                    active.len()
                };
                let cols = span_width(cell.col_span, end - column, 1);
                let cols = active[column..column + cols]
                    .iter()
                    .take_while(|entry| entry.end <= row_index)
                    .count();
                let rows_left = allowed_row_span(
                    self.native,
                    &spec,
                    active,
                    column,
                    cols,
                    cell.row_span,
                    cells.as_slice(),
                );
                let rows = span_width(cell.row_span, rows_left, 1);
                if rows > 1 {
                    active.at_mut(column..column + cols).fill(Span {
                        end: row_index + rows,
                        cols,
                    });
                }
                if cell.align != Alignment::AlignDefault {
                    cell_flow.alignment = alignment(cell.align);
                }
                if !self.native {
                    cell_flow.alignment = cell_flow.alignment.union(flow.alignment);
                }
                open_cell(out, cols, (rows > 1).then_some("restart"));
                if cell.content.is_empty() {
                    self.empty_table_cell(out);
                } else {
                    self.cell_content(out, &cell.content, cell_flow, depth)?;
                }
                column += cols;
            } else {
                open_cell(out, 1, None);
                self.empty_table_cell(out);
                column += 1;
            }
            out.raw("</w:tc>");
            self.budget.check()?;
        }
        Ok(())
    }

    pub(super) fn figure(
        &mut self,
        out: &mut Xml,
        attr: &Attr,
        caption: &Caption,
        blocks: &[Block],
        flow: Flow<'_>,
        depth: usize,
    ) -> Result<()> {
        self.figure_count += 1;
        let mut single_image = None;
        let mut missing_image = None;
        if let [Block::Plain(inlines) | Block::Para(inlines)] = blocks
            && let [Inline::Image(b)] = inlines.as_slice()
        {
            let (_, alt, target) = &**b;
            if self.ensure_image(&target.url)? {
                single_image = Some(if caption.long.is_empty() {
                    "Figure"
                } else {
                    "CaptionedFigure"
                });
            } else {
                missing_image = Some((alt.as_slice(), target));
            }
        }
        let above = self.options.figure_caption_position == CaptionPosition::CaptionAbove;
        let mut content = if single_image.is_some() {
            out.fragment()
        } else {
            self.budget.xml()
        };
        if let Some(style) = single_image {
            self.blocks(
                &mut content,
                blocks,
                Flow {
                    style: Some(style),
                    ..flow
                },
                depth + 1,
            )?;
        } else if blocks.is_empty() {
            // Pandoc writes an empty figure table for a figure with no content.
            if !self.native {
                self.open_figure_table(&mut content);
                content.raw("<w:tblGrid /></w:tbl>");
            }
        } else {
            self.charge_cells(1, blocks.len())?;
            self.open_figure_table(&mut content);
            content.raw("<w:tblGrid>");
            let fraction = 1.0 / blocks.len() as f64;
            let width = if self.native {
                (self.width as f64 / blocks.len() as f64).round()
            } else {
                pandoc_grid_width(fraction)
            };
            for _ in blocks {
                content.fill("<w:gridCol w:w=\"\0\" />", &[Arg::I64(width as i64)]);
            }
            content.raw("</w:tblGrid>");
            if !self.native {
                self.figure_scales.push(fraction);
            }
            let row = self.figure_row(&mut content, blocks, missing_image, flow, depth);
            if !self.native {
                self.figure_scales.pop();
            }
            row?;
            content.raw("</w:tbl>");
        }
        let mut label = out.fragment();
        self.caption(&mut label, attr, caption, true, flow, depth + 1)?;
        let bookmark = self.block_bookmark(out, &attr.id);
        if above {
            out.append(label);
            out.append(content);
        } else {
            out.append(content);
            out.append(label);
        }
        block_bookmark_end(out, bookmark);
        self.first = true;
        Ok(())
    }

    fn open_figure_table(&self, content: &mut Xml) {
        content.raw(r#"<w:tbl><w:tblPr><w:tblStyle w:val=""#);
        content.escaped(self.styles.id(Kind::Table, "FigureTable"));
        content.raw_cold(crate::cold::FIG_TBL_MID);
    }

    /// Writes the row of a figure table: one cell for each block.
    fn figure_row(
        &mut self,
        content: &mut Xml,
        blocks: &[Block],
        missing_image: Option<(&[Inline], &Target)>,
        flow: Flow<'_>,
        depth: usize,
    ) -> Result<()> {
        content.raw("<w:tr>");
        for block in blocks {
            open_cell(content, 1, None);
            let mut cell_flow = Flow {
                style: matches!(block, Block::Plain(_)).then_some("Compact"),
                alignment: if self.native {
                    Justifications::CENTER
                } else {
                    Justifications::CENTER.union(flow.alignment)
                },
                level: if self.native { 0 } else { flow.level },
                run: flow.run,
                bidi: flow.bidi,
                ..Flow::default()
            };
            self.first = true;
            if let Some((alt, target)) = missing_image {
                self.open_paragraph(content, &mut cell_flow, None);
                self.image_description(content, alt, target, flow.run, depth + 3)?;
                content.raw("</w:p>");
            } else {
                self.cell_content(content, std::slice::from_ref(block), cell_flow, depth + 1)?;
            }
            content.raw("</w:tc>");
        }
        content.raw("</w:tr>");
        Ok(())
    }

    fn empty_table_cell(&mut self, out: &mut Xml) {
        self.open_paragraph(out, &mut Flow::default(), Some("Compact"));
        out.raw("</w:p>");
    }

    fn cell_content(
        &mut self,
        out: &mut Xml,
        blocks: &[Block],
        flow: Flow<'_>,
        depth: usize,
    ) -> Result<()> {
        let mut content = self.budget.xml();
        self.first = true;
        self.blocks(&mut content, blocks, flow, depth)?;
        if content.needs_paragraph_at_cell_end() {
            content.raw("<w:p />");
        }
        out.append(content);
        Ok(())
    }

    fn caption(
        &mut self,
        out: &mut Xml,
        attr: &Attr,
        caption: &Caption,
        figure: bool,
        mut flow: Flow<'_>,
        depth: usize,
    ) -> Result<()> {
        let style = if figure {
            "ImageCaption"
        } else {
            "TableCaption"
        };
        flow.style = Some(style);
        if !self.native {
            // Pandoc indents a figure caption in a list item but not a table
            // caption. A `Plain` block in a figure caption keeps the caption style.
            if figure {
                flow.plain_is_compact = false;
            } else {
                flow.level = 0;
            }
        }
        // Live fields number each caption with a `SEQ` field, as
        // `native_numbering` does. So does native mode for a Word caption
        // whose label a `REF` field shows: the DOCX reader drops the label,
        // and its bookmark stays at the start. In native mode, a caption
        // with its own `SEQ` field keeps it, with the label bookmarks
        // around the label.
        let own_seq = self.native && has_seq_field(&caption.long);
        let shown = self.native
            && caption_anchors(caption)
                .iter()
                .any(|anchor| self.ref_targets.contains(*anchor));
        let numbered = (self.options.extensions.contains(Extension::NativeNumbering)
            || self.live_citations
            || shown)
            && !own_seq;
        if !numbered || caption.long.is_empty() {
            if own_seq {
                let names = self.label_bookmarks(attr, caption, None);
                if let Some(blocks) = wrap_label(&caption.long, &names) {
                    return self.blocks(out, &blocks, flow, depth);
                }
            }
            return self.blocks(out, &caption.long, flow, depth);
        }
        let (term, field_name, lower_name, number) = if figure {
            (Term::Figure, "Figure", "figure", self.figure_count)
        } else {
            (Term::Table, "Table", "table", self.table_count)
        };
        let label = self.context.term(term);
        let names = if self.native {
            let generated = weavon_data::prefix_u64(lower_name, number as u64);
            self.label_bookmarks(attr, caption, Some(&generated))
        } else if attr.id.is_empty() {
            vec![weavon_data::prefix_u64(lower_name, number as u64)]
        } else {
            vec![weavon_data::concat2("ref_", &(attr.id))]
        };
        self.open_paragraph(out, &mut flow, None);
        let bookmarks: Vec<_> = names.iter().map(|name| self.bookmark(out, name)).collect();
        flow.run.text(out, &weavon_data::concat2(&label, "\u{a0}"));
        out.fill_cold(
            crate::cold::SEQ_FIELD,
            &[Arg::Raw(field_name), Arg::U64(number as u64)],
        );
        for bookmark in bookmarks.into_iter().rev() {
            bookmark_end(out, bookmark);
        }
        let remainder = if let Some((Block::Plain(inlines) | Block::Para(inlines), remainder)) =
            caption.long.split_first()
        {
            // In native mode, the label bookmarks of the caption are now
            // around the label.
            let skip = if self.native {
                label_anchors(inlines).len()
            } else {
                0
            };
            let mut pieces = vec![Piece::Text(": ")];
            pieces.extend(inlines.at(skip..).iter().map(Piece::Inline));
            self.pieces(out, &pieces, flow.run, depth + 1)?;
            remainder
        } else {
            &caption.long
        };
        out.raw("</w:p>");
        self.blocks(out, remainder, flow, depth)
    }

    /// Returns the names of the bookmarks around the label of a caption in
    /// native mode. A `REF` field shows the text of such a bookmark, so the
    /// bookmark must contain the label and its number, not only a point.
    /// The names are those of the anchors at the start of the caption,
    /// which the DOCX reader keeps from a Word caption. Without an anchor,
    /// the name is the planned name for the identifier of the figure or
    /// table, or else a new name from `generated`.
    fn label_bookmarks(
        &mut self,
        attr: &Attr,
        caption: &Caption,
        generated: Option<&str>,
    ) -> Vec<String> {
        let anchors = caption_anchors(caption);
        if !anchors.is_empty() {
            return anchors.into_iter().map(str::to_owned).collect();
        }
        if let Some((_, name)) = self
            .caption_bookmarks
            .iter()
            .find(|(k, _)| k == attr.id.as_str())
        {
            return vec![name.clone()];
        }
        generated
            .map(|base| vec![self.unique_bookmark(base)])
            .unwrap_or_default()
    }
}

/// Returns the identifiers of the anchors at the start of a caption: empty
/// spans with an identifier, before any other inline.
pub(super) fn caption_anchors(caption: &Caption) -> Vec<&str> {
    match caption.long.first() {
        Some(Block::Plain(inlines) | Block::Para(inlines)) => label_anchors(inlines),
        _ => Vec::new(),
    }
}

/// Returns the identifiers of the anchors at the start of `inlines`.
fn label_anchors(inlines: &[Inline]) -> Vec<&str> {
    let mut out = Vec::new();
    for inline in inlines {
        match inline {
            Inline::Span(b)
                if !b.0.id.is_empty()
                    && b.1.is_empty()
                    && b.0.attributes.is_empty()
                    && b.0.classes.iter().all(|class| class == "anchor") =>
            {
                out.push(b.0.id.as_str());
            }
            _ => break,
        }
    }
    out
}

/// Returns the caption blocks with a span for each bookmark of `names`
/// around the label of the first paragraph: the text from the start up to
/// and including the `SEQ` field. The anchors of `names` at the start go.
/// Returns `None` when the first paragraph has no `SEQ` field.
fn wrap_label(blocks: &[Block], names: &[String]) -> Option<Vec<Block>> {
    let (first, rest) = blocks.split_first()?;
    let (Block::Plain(inlines) | Block::Para(inlines)) = first else {
        return None;
    };
    let start = label_anchors(inlines).len();
    let seq = inlines.iter().position(is_seq_field)?;
    if names.is_empty() || seq < start {
        return None;
    }
    let mut label = inlines.at(start..=seq).to_vec();
    for name in names.iter().rev() {
        label = vec![Inline::span(
            Attr::new(name.as_str(), vec![], vec![]),
            label,
        )];
    }
    label.extend_from_slice(inlines.at(seq + 1..));
    let mut out = Vec::with_capacity(blocks.len());
    out.push(match first {
        Block::Para(_) => Block::Para(label),
        _ => Block::Plain(label),
    });
    out.extend_from_slice(rest);
    Some(out)
}

/// Returns `true` when a caption has a `SEQ` field of its own: a
/// `word-field` span from the native DOCX reader.
fn has_seq_field(blocks: &[Block]) -> bool {
    blocks.iter().any(|block| match block {
        Block::Plain(inlines) | Block::Para(inlines) => inlines.iter().any(is_seq_field),
        _ => false,
    })
}

/// Returns `true` for a `word-field` span of a `SEQ` field, or a wrapper span
/// (such as a tracked-change revision) that contains one.
fn is_seq_field(inline: &Inline) -> bool {
    match inline {
        Inline::Span(b)
            if b.0.has_class("word-field")
                && b.0.get("instruction").is_some_and(|instruction| {
                    instruction
                        .split_whitespace()
                        .next()
                        .is_some_and(|word| word.eq_ignore_ascii_case("SEQ"))
                }) =>
        {
            true
        }
        Inline::Span(b) => b.1.iter().any(is_seq_field),
        _ => false,
    }
}

fn alignment(align: Alignment) -> Justifications {
    match align {
        Alignment::AlignDefault => Justifications::NONE,
        Alignment::AlignLeft => Justifications::LEFT,
        Alignment::AlignRight => Justifications::RIGHT,
        Alignment::AlignCenter => Justifications::CENTER,
    }
}

fn open_cell(out: &mut Xml, cols: usize, merge: Option<&str>) {
    if cols == 1 && merge.is_none() {
        out.raw("<w:tc><w:tcPr />");
        return;
    }
    out.raw("<w:tc><w:tcPr>");
    if cols > 1 || merge == Some("continue") {
        out.fill("<w:gridSpan w:val=\"\0\" />", &[Arg::U64(cols as u64)]);
    }
    if let Some(merge) = merge {
        out.fill("<w:vMerge w:val=\"\0\" />", &[Arg::Raw(merge)]);
    }
    out.raw("</w:tcPr>");
}

fn span_width(value: i64, available: usize, minimum: i64) -> usize {
    usize::try_from(value.max(minimum))
        .unwrap_or(usize::MAX)
        .min(available)
}

fn allowed_row_span(
    native: bool,
    spec: &RowSpec<'_>,
    active: &[Span],
    col: usize,
    col_span: usize,
    requested: i64,
    remaining_cells: &[weavon_ast::Cell],
) -> usize {
    let section_left = spec.section_end - spec.row_index;
    let wanted = usize::try_from(requested.max(1))
        .unwrap_or(usize::MAX)
        .min(spec.all_rows.len() - spec.row_index);
    if !native {
        return section_left;
    }
    if wanted <= 1 {
        return 1;
    }
    let mut allowed = 1;
    for candidate in 2..=wanted {
        if !span_fits(
            spec,
            active,
            col,
            col_span,
            spec.row_index + candidate,
            remaining_cells,
        ) {
            break;
        }
        allowed = candidate;
    }
    allowed
}

struct RowPlacement {
    row_index: usize,
    row_head: usize,
    section_end: usize,
    total_rows: usize,
    start_col: usize,
}

fn span_fits(
    spec: &RowSpec<'_>,
    active: &[Span],
    col: usize,
    col_span: usize,
    candidate_end: usize,
    remaining_cells: &[weavon_ast::Cell],
) -> bool {
    let mut ends: Vec<usize> = active.iter().map(|s| s.end).collect();
    ends[col..col + col_span].fill(candidate_end);
    let mut max_end = candidate_end;
    let total_rows = spec.all_rows.len();
    let first = RowPlacement {
        row_index: spec.row_index,
        row_head: spec.row_head,
        section_end: spec.section_end,
        total_rows,
        start_col: col + col_span,
    };
    if !place_docx_cells(&mut ends, &mut max_end, first, remaining_cells) {
        return false;
    }
    let mut r = spec.row_index + 1;
    while r < total_rows && r < max_end {
        let (row, _, row_head, section_end) = spec.all_rows[r];
        let next = RowPlacement {
            row_index: r,
            row_head,
            section_end,
            total_rows,
            start_col: 0,
        };
        if !place_docx_cells(&mut ends, &mut max_end, next, &row.cells) {
            return false;
        }
        r += 1;
    }
    true
}

fn place_docx_cells(
    ends: &mut [usize],
    max_end: &mut usize,
    place: RowPlacement,
    cells: &[weavon_ast::Cell],
) -> bool {
    let width = ends.len();
    let mut col = place.start_col;
    for cell in cells {
        while col < width && ends[col] > place.row_index {
            col += 1;
        }
        if col >= width {
            return false;
        }
        let end_col = if col < place.row_head {
            place.row_head
        } else {
            width
        };
        let span = span_width(cell.col_span, end_col - col, 1);
        let avail = ends[col..col + span]
            .iter()
            .take_while(|&&end| end <= place.row_index)
            .count();
        if avail == 0 {
            return false;
        }
        let rs = span_width(cell.row_span, place.section_end - place.row_index, 1);
        let end = (place.row_index + rs).min(place.total_rows);
        ends[col..col + avail].fill(end);
        *max_end = (*max_end).max(end);
        col += avail;
    }
    true
}

/// Returns the width in twips of a grid column as <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> writes it: a
/// fraction of a fixed text width of 7920 twips, rounded down. The page of
/// the reference document changes only images.
fn pandoc_grid_width(fraction: f64) -> f64 {
    let width = (fraction * 7920.0).floor();
    if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    }
}

fn table_limit() -> Error {
    crate::writer::parse_err(crate::cold::get(crate::cold::ERR_TABLE_LIMIT))
}
