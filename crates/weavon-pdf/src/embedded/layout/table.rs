use super::*;

#[derive(Clone, Copy)]
pub(super) struct TableGeometry<'a> {
    pub(super) lefts: &'a [f64],
    pub(super) widths: &'a [f64],
    pub(super) size: f64,
    pub(super) lh: f64,
    pub(super) pad: f64,
}

impl<'d> Layout<'d, '_> {
    pub(super) fn table(&mut self, table: &'d Table, x: f64, w: f64, depth: usize) -> Result<()> {
        let tbl_idx = self.table_counter;
        self.table_counter += 1;
        self.flush_gap();
        let sx = self.shift_x(x);
        self.anchor_here(&table.attr.id, sx);
        if table.attr.id.is_empty() {
            self.anchor_here(&cat_u("__weavon_lot_", tbl_idx as u64, ""), sx);
        }
        let caption_below = self.s.table_caption_position == CaptionPosition::CaptionBelow;
        if !caption_below && !table.caption.long.is_empty() {
            self.caption(&table.caption.long, x, w, depth)?;
            self.flush_gap();
        }
        let base_size = self.s.font_size * 0.9;
        let base_pad = 4.0;
        let sections = collect_table_sections(table);
        let est_cols = estimate_table_columns(table, &sections);

        // For tables up to 24 columns, probe cell metrics side-effect-free so
        // wide portrait tables (including merged-column reports) can tighten
        // padding or step font size smoothly without duplicating links/notes.
        let (eff_size, eff_pad) = if est_cols > 1 && est_cols <= 24 {
            let probe =
                self.build_table_flows(table, &sections, base_size, base_pad, depth, true)?;
            select_table_density(probe.columns, &probe.minimum, w, base_size, base_pad)
        } else {
            (base_size, base_pad)
        };
        let size = eff_size;
        let lh = size * 1.35;

        let BuiltTableFlows {
            flows,
            columns,
            truncated_columns,
            natural,
            minimum,
            spanned_metrics,
        } = self.build_table_flows(table, &sections, size, eff_pad, depth, false)?;
        if columns == 0 {
            return Ok(());
        }

        let minimum_total: f64 = minimum.iter().map(|m| m + 2.0 * eff_pad).sum();
        let too_narrow = columns > 1 && (w / columns as f64) < (size * 2.5);
        let finite_overflow = minimum_total.is_finite() && columns > 4 && minimum_total > w * 1.15;

        // Partition tables that still cannot fit legibly in one portrait width
        // into horizontal column bands, respecting column spans whenever a
        // span-safe cut exists and cleanly clipping ultra-wide banner spans.
        let bands: Vec<Range<usize>> = if too_narrow || (columns > 6 && minimum_total > w * 1.25) {
            plan_table_bands(columns, &minimum, &flows, w, eff_pad, size)
        } else {
            std::iter::once(0..columns).collect()
        };

        if truncated_columns || bands.len() > 1 || too_narrow || finite_overflow {
            self.pending_diagnostics.push(
                Diagnostic::warning(
                    "W_PDF_TABLE_OVERFLOW",
                    {
                        let mut nw = String::new();
                        push_num(&mut nw, w);
                        cat_us(
                            "Table with ",
                            columns as u64,
                            " columns exceeds the available width (",
                            &nw,
                            "pt); columns were wrapped or split across horizontal bands.",
                        )
                    },
                )
                .with_help("Use landscape orientation (-V geometry:landscape) or fewer columns for wide tables."),
            );
        }

        let head_count = table.head.rows.len().min(flows.len());
        let frame_pad = self.reserved_bottom_pad();
        let page_room = (self.top() - self.bottom() - 2.0 * frame_pad).max(1.0);

        for (band_idx, band) in bands.iter().enumerate() {
            if band_idx > 0 {
                let gap = self.para_gap();
                self.gap(gap);
                self.flush_gap();
            }
            let band_cols = band.len();
            let pad = if (w / band_cols as f64) < 12.0 {
                (w / band_cols as f64 * 0.15).clamp(0.5, eff_pad)
            } else {
                eff_pad
            };
            let widths = if bands.len() == 1 {
                column_widths(table, &natural, &minimum, w, 2.0 * pad)
            } else {
                let mut band_nat = natural.get(band.clone()).unwrap_or(&[]).to_vec();
                let mut band_min = minimum.get(band.clone()).unwrap_or(&[]).to_vec();
                let band_spans: Vec<(usize, usize, f64, f64)> = spanned_metrics
                    .iter()
                    .filter_map(|&(col, span, nat, min_w)| {
                        let end = col + span;
                        if end <= band.start || col >= band.end {
                            return None;
                        }
                        let cs = col.max(band.start);
                        let ce = end.min(band.end);
                        let lspan = ce - cs;
                        if lspan > 1 {
                            Some((cs - band.start, lspan, nat, min_w))
                        } else {
                            None
                        }
                    })
                    .collect();
                distribute_spanned_widths(&band_spans, &mut band_nat, &mut band_min, 2.0 * pad);
                shared_widths_slice(&band_nat, &band_min, w, 2.0 * pad)
            };
            let mut lefts = Vec::with_capacity(band_cols);
            let mut left = x;
            for width in &widths {
                lefts.push(left);
                left += width;
            }

            let layouts = self.band_row_layouts(&flows, band, &widths, pad, size);

            let head_height: f64 = layouts
                .get(..head_count)
                .unwrap_or(&[])
                .iter()
                .map(|row| {
                    let lines = row.cells.iter().map(|cell| cell.lines.len()).max();
                    lines.unwrap_or(0).max(1) as f64 * lh + 2.0 * pad
                })
                .sum();
            let repeat_count = if page_room - head_height >= lh + 2.0 * pad {
                head_count
            } else {
                0
            };
            let geometry = TableGeometry {
                lefts: &lefts,
                widths: &widths,
                size,
                lh,
                pad,
            };
            for (index, row) in layouts.iter().enumerate() {
                self.ctx.check_deadline()?;
                let repeat = if index >= head_count {
                    layouts.get(..repeat_count).unwrap_or(&[])
                } else {
                    &[]
                };
                self.table_row(row, &geometry, repeat)?;
            }
        }
        if caption_below && !table.caption.long.is_empty() {
            self.gap(size * 0.45);
            self.flush_gap();
            self.caption(&table.caption.long, x, w, depth)?;
        }
        let gap = self.para_gap();
        self.gap(gap);
        Ok(())
    }

    fn band_row_layouts(
        &mut self,
        flows: &[(bool, Vec<CellFlow>, Vec<SpannedGap>)],
        band: &Range<usize>,
        widths: &[f64],
        pad: f64,
        size: f64,
    ) -> Vec<RowLayout> {
        let mut layouts: Vec<RowLayout> = Vec::with_capacity(flows.len());
        for (header, cells, spanned_gaps) in flows {
            let row_elem = self.tags.create("TR", self.tags.top());
            let mut cell_layouts = Vec::new();
            for cell in cells {
                let cell_end = cell.col + cell.col_span;
                if cell_end <= band.start || cell.col >= band.end {
                    continue;
                }
                let clipped_start = cell.col.max(band.start);
                let clipped_end = cell_end.min(band.end);
                let local_col = clipped_start - band.start;
                let local_span = clipped_end - clipped_start;
                let width: f64 = widths
                    .get(local_col..local_col + local_span)
                    .unwrap_or(&[])
                    .iter()
                    .sum();
                let elem = self
                    .tags
                    .create(if *header { "TH" } else { "TD" }, row_elem);
                let mut attributes = String::from("/O /Table");
                if *header {
                    attributes.push_str(" /Scope /Column");
                }
                if local_span > 1 {
                    {
                        attributes.push_str(" /ColSpan ");
                        push_u64(&mut attributes, local_span as u64);
                    }
                }
                if cell.row_span > 1 {
                    {
                        attributes.push_str(" /RowSpan ");
                        push_u64(&mut attributes, cell.row_span as u64);
                    }
                }
                if *header || local_span > 1 || cell.row_span > 1 {
                    self.tags.set_attributes(elem, attributes);
                }
                let cell_dir = paragraph_base_direction(&cell.pieces, self.effective_dir());
                let cell_lines = self.wrap_table_cell(
                    &cell.pieces,
                    (width - 2.0 * pad).max(1.0),
                    size,
                    cell.align,
                    cell_dir,
                );
                cell_layouts.push(CellLayout {
                    col: local_col,
                    span: local_span,
                    row_span: cell.row_span,
                    align: cell.align,
                    fill: cell.fill,
                    lines: cell_lines,
                    elem,
                });
            }
            let local_gaps: Vec<SpannedGap> = spanned_gaps
                .iter()
                .filter_map(|g| {
                    let g_end = g.col + g.col_span;
                    if g_end <= band.start || g.col >= band.end {
                        return None;
                    }
                    let cs = g.col.max(band.start);
                    let ce = g_end.min(band.end);
                    Some(SpannedGap {
                        col: cs - band.start,
                        col_span: ce - cs,
                        is_bottom: g.is_bottom,
                        fill: g.fill,
                    })
                })
                .collect();
            layouts.push(RowLayout {
                header: *header,
                cells: cell_layouts,
                spanned_gaps: local_gaps,
            });
        }
        layouts
    }

    pub(super) fn build_table_flows(
        &mut self,
        table: &'d Table,
        sections: &[Vec<(&'d Row, bool)>],
        size: f64,
        pad: f64,
        depth: usize,
        measure: bool,
    ) -> Result<BuiltTableFlows> {
        let mut flows: Vec<(bool, Vec<CellFlow>, Vec<SpannedGap>)> = Vec::new();
        let mut columns = table.col_specs.len().min(MAX_TABLE_COLUMNS);
        let mut truncated_columns = table.col_specs.len() > MAX_TABLE_COLUMNS;
        let mut natural = vec![0.0f64; columns];
        let mut minimum = vec![0.0f64; columns];
        let mut spanned_metrics: Vec<(usize, usize, f64, f64)> = Vec::new();

        for section in sections {
            let sec_len = section.len();
            // Active spans from earlier rows in this section:
            // `(col, col_span, remaining_rows, background)`.
            let mut active_spans: Vec<(usize, usize, usize, Option<Rgb>)> = Vec::new();
            for (row_idx, (row, header)) in section.iter().enumerate() {
                self.ctx.check_deadline()?;
                let remaining_in_section = sec_len - row_idx;
                let max_occ = active_spans
                    .iter()
                    .map(|&(c, cs, _, _)| c + cs)
                    .max()
                    .unwrap_or(0);
                let mut occupied_col = vec![false; max_occ];
                let mut spanned_gaps = Vec::with_capacity(active_spans.len());
                for &(c, cs, rem, fill) in &active_spans {
                    if let Some(slots) = occupied_col.get_mut(c..c + cs) {
                        slots.fill(true);
                    }
                    spanned_gaps.push(SpannedGap {
                        col: c,
                        col_span: cs,
                        is_bottom: rem == 1,
                        fill,
                    });
                }

                let mut style = self.style(size);
                style.bold = *header;
                self.apply_classes(&row.attr, &mut style);
                let mut col = 0usize;
                let mut cells = Vec::new();
                let mut new_spans: Vec<(usize, usize, usize, Option<Rgb>)> = Vec::new();
                for cell in &row.cells {
                    while occupied_col.get(col).copied().unwrap_or(false) {
                        col += 1;
                    }
                    if col >= MAX_TABLE_COLUMNS {
                        truncated_columns = true;
                        break;
                    }
                    let requested_span = usize::try_from(cell.col_span.max(1)).unwrap_or(1);
                    if col.saturating_add(requested_span) > MAX_TABLE_COLUMNS {
                        truncated_columns = true;
                    }
                    let mut col_span = requested_span.min(MAX_TABLE_COLUMNS - col);
                    // Avoid overlapping an already occupied `rowspan` column to the right.
                    for offset in 1..col_span {
                        if occupied_col.get(col + offset).copied().unwrap_or(false) {
                            col_span = offset;
                            break;
                        }
                    }
                    let row_span = usize::try_from(cell.row_span.max(1))
                        .unwrap_or(1)
                        .min(remaining_in_section);
                    let end_col = col + col_span;
                    if end_col > columns {
                        columns = end_col;
                        natural.resize(columns, 0.0);
                        minimum.resize(columns, 0.0);
                    }
                    let mut align = match cell.align {
                        Alignment::AlignDefault => table
                            .col_specs
                            .get(col)
                            .map_or(Align::Start, |spec| Align::from_alignment(&spec.align)),
                        ref other => Align::from_alignment(other),
                    };
                    if let Some(inline_style) = cell
                        .attr
                        .attributes
                        .iter()
                        .find(|(k, _)| k == "style")
                        .map(|(_, v)| css::inline_style(v))
                        && let Some(a) = inline_style.text_align
                    {
                        align = a;
                    }
                    let cell_rule = self
                        .resolve_element_box_rule(if *header { "th" } else { "td" }, &cell.attr);
                    let fill = cell_rule.fill.flatten();
                    let mut cell_style = style.clone();
                    if let Some(color) = cell_rule.color {
                        cell_style.color = color;
                    }
                    self.apply_cell_classes(&cell.attr, &mut cell_style);
                    let pieces = if measure {
                        self.measure_flow(&cell.content, &cell_style, depth)?
                    } else {
                        self.flow(&cell.content, &cell_style, depth)?
                    };
                    let measure_cfg = self.table_cell_break_config(f64::INFINITY, size, align);
                    let (cell_nat, cell_min) =
                        knuth_plass::measure_cell_bounds(&pieces, measure_cfg, &mut self.ts);
                    if col_span == 1 {
                        if let Some(slot) = natural.get_mut(col) {
                            *slot = slot.max(cell_nat);
                        }
                        if let Some(slot) = minimum.get_mut(col) {
                            *slot = slot.max(cell_min);
                        }
                    } else {
                        spanned_metrics.push((col, col_span, cell_nat, cell_min));
                    }
                    if row_span > 1 {
                        new_spans.push((col, col_span, row_span - 1, fill));
                    }
                    cells.push(CellFlow {
                        col,
                        col_span,
                        row_span,
                        align,
                        fill,
                        pieces,
                    });
                    col += col_span;
                }
                if max_occ > columns {
                    columns = max_occ.min(MAX_TABLE_COLUMNS);
                    natural.resize(columns, 0.0);
                    minimum.resize(columns, 0.0);
                }
                flows.push((*header, cells, spanned_gaps));
                active_spans.retain_mut(|span_entry| {
                    span_entry.2 = span_entry.2.saturating_sub(1);
                    span_entry.2 > 0
                });
                active_spans.extend(new_spans);
            }
        }
        distribute_spanned_widths(&spanned_metrics, &mut natural, &mut minimum, 2.0 * pad);
        Ok(BuiltTableFlows {
            flows,
            columns,
            truncated_columns,
            natural,
            minimum,
            spanned_metrics,
        })
    }

    /// Draws one table row. A row that does not fit goes to the next page,
    /// and a row taller than a page splits between pages. After each page
    /// break, the header rows in `repeat` draw again.
    pub(super) fn table_row(
        &mut self,
        row: &RowLayout,
        geometry: &TableGeometry<'_>,
        repeat: &[RowLayout],
    ) -> Result<()> {
        let lh = geometry.lh;
        let pad = geometry.pad;
        let total = row
            .cells
            .iter()
            .map(|cell| cell.lines.len())
            .max()
            .unwrap_or(0)
            .max(1);
        let page_lines =
            ((self.top() - self.bottom() - 2.0 * self.reserved_bottom_pad() - 2.0 * pad) / lh)
                .floor();
        let mut start = 0;
        // After a page break, the row draws at least one line, so the loop
        // always ends.
        let mut fresh = false;
        loop {
            let fit = ((self.y - self.content_bottom() - 2.0 * pad) / lh).floor();
            let remaining = total - start;
            if remaining as f64 <= fit {
                return self.table_segment(row, geometry, start, total);
            }
            let whole_row_fits_on_new_page = start == 0 && remaining as f64 <= page_lines;
            if !fresh && !self.at_top() && (fit < 1.0 || whole_row_fits_on_new_page) {
                self.table_break(geometry, repeat)?;
                fresh = true;
                continue;
            }
            let count = (fit.max(1.0) as usize).min(remaining);
            self.table_segment(row, geometry, start, start + count)?;
            start += count;
            if start >= total {
                return Ok(());
            }
            self.table_break(geometry, repeat)?;
            fresh = true;
        }
    }

    /// Starts a new page and draws the header rows again. The repeated
    /// rows are artifact content, as the first copy is the document content.
    pub(super) fn table_break(
        &mut self,
        geometry: &TableGeometry<'_>,
        repeat: &[RowLayout],
    ) -> Result<()> {
        self.new_page()?;
        self.tags.begin_artifact();
        let result = repeat
            .iter()
            .try_for_each(|header| self.table_row(header, geometry, &[]));
        self.tags.end_artifact();
        result
    }

    pub(super) fn table_segment(
        &mut self,
        row: &RowLayout,
        geometry: &TableGeometry<'_>,
        from: usize,
        to: usize,
    ) -> Result<()> {
        let TableGeometry {
            lefts,
            widths,
            size,
            lh,
            pad,
        } = *geometry;
        let top = self.y;
        let line_count = to.saturating_sub(from);
        let mut line_above = vec![0.0f64; line_count];
        let mut line_below = vec![0.0f64; line_count];
        for cell in &row.cells {
            let end = to.min(cell.lines.len());
            for (offset, line) in cell
                .lines
                .get(from.min(end)..end)
                .unwrap_or(&[])
                .iter()
                .enumerate()
            {
                let (above, below) = line.line_vertical_extra(size, lh, &self.ts);
                if let Some(slot) = line_above.get_mut(offset) {
                    *slot = slot.max(above.max(0.0));
                }
                if let Some(slot) = line_below.get_mut(offset) {
                    *slot = slot.max(below.max(0.0));
                }
            }
        }
        let mut line_tops = Vec::with_capacity(line_count);
        let mut cursor_y = top - pad;
        for offset in 0..line_count {
            let above = line_above.get(offset).copied().unwrap_or(0.0);
            let below = line_below.get(offset).copied().unwrap_or(0.0);
            cursor_y -= above;
            line_tops.push(cursor_y);
            cursor_y -= lh + below;
        }
        let height = (top - (cursor_y - pad)).max(line_count as f64 * lh + 2.0 * pad);
        let total_width: f64 = widths.iter().sum();
        let z = self.frame_z + self.frames.len() + 1;
        if row.header {
            let fill_x = self.shift_x(lefts.first().copied().unwrap_or(0.0));
            let out = self.bg(z);
            fill(out, TABLE_HEAD, fill_x, top - height, total_width, height);
        }
        let mut grid = String::new();
        for cell in &row.cells {
            let cell_x = lefts.get(cell.col).copied().unwrap_or(0.0);
            let cell_w: f64 = widths
                .get(cell.col..cell.col + cell.span)
                .unwrap_or(&[])
                .iter()
                .sum();
            if let Some(color) = cell.fill {
                let fill_x = self.shift_x(cell_x);
                let out = self.bg(z);
                fill(out, color, fill_x, top - height, cell_w, height);
            }
            let end = to.min(cell.lines.len());
            self.tags.push(cell.elem);
            for (offset, line) in cell
                .lines
                .get(from.min(end)..end)
                .unwrap_or(&[])
                .iter()
                .enumerate()
            {
                let line_top = line_tops
                    .get(offset)
                    .copied()
                    .unwrap_or(top - pad - offset as f64 * lh);
                self.draw_line(
                    line,
                    cell_x + pad,
                    cell_w - 2.0 * pad,
                    line_top,
                    lh,
                    size,
                    cell.align,
                );
            }
            self.tags.end();
            if cell.row_span <= 1 {
                stroke_rect(
                    &mut grid,
                    GRID,
                    self.shift_x(cell_x),
                    top - height,
                    cell_w,
                    height,
                );
            } else {
                stroke_cell_edges(
                    &mut grid,
                    GRID,
                    self.shift_x(cell_x),
                    top - height,
                    cell_w,
                    height,
                    true,
                    false,
                );
            }
        }
        for gap in &row.spanned_gaps {
            let cell_x = lefts.get(gap.col).copied().unwrap_or(0.0);
            let cell_w: f64 = widths
                .get(gap.col..gap.col + gap.col_span)
                .unwrap_or(&[])
                .iter()
                .sum();
            if let Some(color) = gap.fill {
                let fill_x = self.shift_x(cell_x);
                let out = self.bg(z);
                fill(out, color, fill_x, top - height, cell_w, height);
            }
            stroke_cell_edges(
                &mut grid,
                GRID,
                self.shift_x(cell_x),
                top - height,
                cell_w,
                height,
                false,
                gap.is_bottom,
            );
        }
        self.fg(Mark::Artifact).push_str(&grid);
        self.y -= height;
        self.check_size()
    }
}
