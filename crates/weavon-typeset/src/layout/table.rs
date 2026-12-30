use super::*;
use crate::source::{RowRule, indented};
use crate::tags::DOCUMENT;
use weavon_ast::walk::query_inlines;

mod grid;
mod rows;

use grid::REPEATED;
use rows::{Repeat, TableRow};

#[derive(Clone, Copy)]
pub(super) struct TableGeometry<'a> {
    pub(super) lefts: &'a [f64],
    pub(super) widths: &'a [f64],
    pub(super) size: f64,
    pub(super) lh: f64,
    pub(super) pad: Pad,
    /// Each paragraph of a cell keeps its own line height, as in Word. Else
    /// the lines of the cells of a row share their baselines.
    pub(super) word: bool,
    pub(super) table_edges: [Option<Edge>; 4],
    pub(super) collapsed: bool,
}

#[derive(Clone, Copy)]
pub(super) struct WordTable {
    pub(super) size: f64,
    pub(super) lh: f64,
    pub(super) pad: Pad,
}

#[derive(Clone, Copy)]
pub(super) struct LineBox {
    before: f64,
    after: f64,
    /// The indents from the edges of the cell text.
    start: f64,
    end: f64,
    /// A list label, which shares its height with the line after it.
    label: bool,
    size: f64,
    lh: f64,
    align: Align,
}

impl LineBox {
    fn plain(size: f64, lh: f64, align: Align) -> Self {
        Self {
            before: 0.0,
            after: 0.0,
            start: 0.0,
            end: 0.0,
            label: false,
            size,
            lh,
            align,
        }
    }

    fn height(&self) -> f64 {
        self.before
            + if self.label {
                0.0
            } else {
                self.lh + self.after
            }
    }
}

pub(super) struct WordPara {
    label: Range<usize>,
    /// The places of the label and of the first line, from the start of the
    /// other lines.
    label_at: f64,
    first: f64,
    pieces: Range<usize>,
    line: LineBox,
}

impl CellFlow {
    pub(super) fn resolved_pad(&self, default: Pad) -> Pad {
        Pad {
            top: self.pad[0].unwrap_or(default.top),
            end: self.pad[1].unwrap_or(default.end),
            bottom: self.pad[2].unwrap_or(default.bottom),
            start: self.pad[3].unwrap_or(default.start),
        }
    }
}

fn css_valign(align: Option<VerticalAlign>) -> Option<f64> {
    match align? {
        VerticalAlign::Top | VerticalAlign::TextTop | VerticalAlign::Baseline => Some(0.0),
        VerticalAlign::Middle => Some(0.5),
        VerticalAlign::Bottom | VerticalAlign::TextBottom => Some(1.0),
        VerticalAlign::Length(_) | VerticalAlign::Em(_) | VerticalAlign::LineHeight(_) => None,
    }
}

fn css_edges(rule: &BoxRule, default_color: Rgb) -> Edges {
    if !rule.has_border() {
        return None;
    }
    let sides = rule.resolved_borders(default_color);
    Some(sides.map(|side| {
        side.map(|(color, width)| Edge {
            width,
            color,
            space: 0.0,
        })
    }))
}

fn cell_fill(
    cell: &BoxRule,
    row: &BoxRule,
    table: Option<Rgb>,
    header: Option<HeaderScope>,
) -> Option<Rgb> {
    let cell_fill = cell.fill;
    let row_fill = row.fill;
    if let Some(Some(color)) = cell_fill {
        Some(color)
    } else if let Some(Some(color)) = row_fill {
        Some(color)
    } else if let Some(color) = table {
        Some(color)
    } else if cell_fill.is_some() || row_fill.is_some() {
        None
    } else {
        header.map(|_| TABLE_HEAD)
    }
}

fn css_table_edges(rule: &BoxRule, default_color: Rgb) -> [Option<Edge>; 4] {
    rule.resolved_borders(default_color).map(|side| {
        side.map(|(color, width)| Edge {
            width,
            color,
            space: 0.0,
        })
    })
}

impl CellLayout {
    fn line_box(&self, k: usize, size: f64, lh: f64) -> LineBox {
        let plain = LineBox::plain(size, lh, self.align);
        self.boxes.get(k).copied().unwrap_or(plain)
    }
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
        let sections = collect_table_sections(table);
        let est_cols = estimate_table_columns(table, &sections);
        let table_rule = self.resolve_element_box_rule("table", &table.attr);
        let table_default_color = table_rule.color.unwrap_or(self.s.color);
        let w = table_rule
            .width
            .and_then(|basis| basis.resolve(w))
            .filter(|width| width.is_finite() && *width > 0.0)
            .unwrap_or(w);
        let caption_below =
            est_cols != 0 && self.s.table_caption_position == CaptionPosition::CaptionBelow;
        if !caption_below && !table.caption.long.is_empty() {
            self.caption(&table.caption.long, x, w, depth)?;
            self.flush_gap();
        }
        if est_cols == 0 {
            return Ok(());
        }
        let word = self.word_table(table);
        let inherited = self.inherited_font_size(self.s.font_size);
        let base_size = self.table_base_size(&table_rule, inherited);
        let base_pad = 4.0;

        // For tables up to 24 columns, probe cell metrics side-effect-free so
        // wide portrait tables (including merged-column reports) can tighten
        // padding or step font size smoothly without duplicating links/notes.
        let (eff_size, eff_pad) = match word {
            Some(word) => (word.size, word.pad.x() / 2.0),
            None if est_cols > 1 && est_cols <= 24 => {
                let probe =
                    self.build_table_flows(table, &sections, base_size, base_pad, w, depth, true)?;
                select_table_density(probe.columns, &probe.minimum, w, base_size, base_pad)
            }
            None => (base_size, base_pad),
        };
        let size = eff_size;
        let lh = word.map_or(size * 1.35, |word| word.lh);

        let BuiltTableFlows {
            flows,
            columns,
            truncated_columns,
            natural,
            minimum,
            spanned_metrics,
        } = self.build_table_flows(table, &sections, size, eff_pad, w, depth, false)?;

        let minimum_total: f64 = minimum.iter().map(|m| m + 2.0 * eff_pad).sum();
        let too_narrow = columns > 1 && (w / columns as f64) < (size * 2.5);
        let finite_overflow = minimum_total.is_finite() && columns > 4 && minimum_total > w * 1.15;

        // Partition tables that still cannot fit legibly in one portrait width
        // into horizontal column bands, respecting column spans whenever a
        // span-safe cut exists and cleanly clipping ultra-wide banner spans.
        let split = too_narrow || (columns > 6 && minimum_total > w * 1.25);
        let bands: Vec<Range<usize>> = if split && word.is_none() {
            plan_table_bands(columns, &minimum, &flows, w, eff_pad, size)
        } else {
            std::iter::once(0..columns).collect()
        };

        if truncated_columns || bands.len() > 1 || too_narrow || finite_overflow {
            self.defer(
                Diagnostic::warning("W_PDF_TABLE_OVERFLOW", {
                    let mut nw = String::new();
                    push_num(&mut nw, w);
                    message(cold_tables::TABLE_OVERFLOW, &[&columns.to_string(), &nw])
                })
                .with_help(cold_tables::text(cold_tables::TABLE_OVERFLOW_HELP)),
            );
        }

        let elems = self.table_elems(&flows, columns);
        let settings = self.s;
        let source = settings.source.table(table);
        let head_count = match source {
            Some(source) => source.header_rows(),
            None => table.head.rows.len(),
        };
        let head_count = head_count.min(flows.len());
        let foot_count = table.foot.rows.len().min(flows.len() - head_count);
        let frame_pad = self.reserved_bottom_pad();
        let page_room = (self.top() - self.bottom() - 2.0 * frame_pad).max(1.0);

        for (band_idx, band) in bands.iter().enumerate() {
            if band_idx > 0 {
                let gap = self.para_gap();
                self.gap(gap);
                self.flush_gap();
            }
            let band_cols = band.len();
            let pad = word.map_or_else(
                || {
                    let pad = if (w / band_cols as f64) < 12.0 {
                        (w / band_cols as f64 * 0.15).clamp(0.5, eff_pad)
                    } else {
                        eff_pad
                    };
                    Pad::even(pad, pad)
                },
                |word| word.pad,
            );
            let area = self.table_area(x, w);
            let widths = if bands.len() == 1 {
                self.table_widths(table, &natural, &minimum, w, pad.x())
            } else {
                let mut band_nat = natural.get(band.clone()).unwrap_or(&[]).to_vec();
                let mut band_min = minimum.get(band.clone()).unwrap_or(&[]).to_vec();
                let mut band_spans: Vec<(usize, usize, f64, f64)> = Vec::new();
                for &(col, span, nat, min_w) in &spanned_metrics {
                    let end = col + span;
                    if end > band.start && col < band.end {
                        let cs = col.max(band.start);
                        let ce = end.min(band.end);
                        if ce - cs > 1 {
                            band_spans.push((cs - band.start, ce - cs, nat, min_w));
                        }
                    }
                }
                distribute_spanned_widths(&band_spans, &mut band_nat, &mut band_min, pad.x());
                shared_widths_slice(&band_nat, &band_min, w, pad.x())
            };
            let mut lefts = Vec::with_capacity(band_cols);
            let total: f64 = widths.iter().sum();
            let mut left = source.map_or(x, |source| {
                let left = source.place.left(x, w, total);
                left.min(area.end - total).max(area.start)
            });
            for width in &widths {
                lefts.push(left);
                left += width;
            }

            let layouts = self.band_row_layouts(&flows, &elems, band, &widths, pad, size)?;
            let rows: Vec<TableRow> = layouts
                .into_iter()
                .enumerate()
                .map(|(index, cells)| TableRow {
                    cells,
                    rule: source.map_or_else(RowRule::default, |source| source.row(index)),
                    first: index == 0,
                    last: index + 1 == flows.len(),
                })
                .collect();
            let table_borders = css_table_edges(&table_rule, table_default_color);
            let geometry = TableGeometry {
                lefts: &lefts,
                widths: &widths,
                size,
                lh,
                pad,
                word: word.is_some(),
                table_edges: table_borders,
                collapsed: table_rule.border_collapse == Some(true),
            };
            let height = |rows: &[TableRow]| -> f64 {
                rows.iter().map(|row| self.row_height(row, &geometry)).sum()
            };
            let (head, body) = rows.split_at(head_count);
            let foot = body.get(body.len() - foot_count..).unwrap_or_default();
            let (head_height, foot_height) = (height(head), height(foot));
            let room = page_room - lh - pad.y();
            let mut repeat = Repeat::NONE;
            if head_height <= room {
                repeat.head = head;
            }
            if head_height + foot_height <= room {
                (repeat.foot, repeat.reserve) = (foot, foot_height);
            }
            for (index, row) in rows.iter().enumerate() {
                self.ctx.check_deadline()?;
                let repeat = if index < head_count || index + foot_count >= rows.len() {
                    &Repeat::NONE
                } else {
                    &repeat
                };
                self.table_row(row, &geometry, repeat)?;
            }
        }
        if caption_below && !table.caption.long.is_empty() {
            self.gap(size * 0.45);
            self.flush_gap();
            self.caption(&table.caption.long, x, w, depth)?;
        }
        if word.is_none() {
            let gap = self.para_gap();
            self.gap(gap);
        }
        Ok(())
    }

    pub(super) fn table_base_size(&self, rule: &BoxRule, inherited: f64) -> f64 {
        if let Some(size) = rule.font_size {
            return size.resolve(inherited).clamp(4.0, 96.0);
        }
        if self.s.sheet.body.font_size.is_some() || (inherited - self.s.font_size).abs() > 0.01 {
            inherited.clamp(4.0, 96.0)
        } else {
            self.s.font_size * 0.9
        }
    }

    pub(super) fn word_table(&self, table: &Table) -> Option<WordTable> {
        let source = self.s.source.table(table)?;
        Some(WordTable {
            size: self.s.font_size,
            lh: self.body_lh(),
            pad: source.pad,
        })
    }

    fn table_area(&self, x: f64, w: f64) -> Range<f64> {
        let (left, text) = self.content_box();
        if self.columns.is_some() || w < text - 0.5 {
            return x..x + w;
        }
        let edge = x - left;
        edge..edge + self.page_geom(self.page).width
    }

    /// The column widths of `table`. The grid of its Word source gives them.
    /// Else the column specs and the content give them.
    pub(super) fn table_widths(
        &self,
        table: &Table,
        natural: &[f64],
        minimum: &[f64],
        w: f64,
        padding: f64,
    ) -> Vec<f64> {
        self.s
            .source
            .table(table)
            .and_then(|source| {
                let area = self.table_area(0.0, w);
                source.widths(natural.len(), w, area.end - area.start)
            })
            .unwrap_or_else(|| column_widths(table, natural, minimum, w, padding))
    }

    fn band_row_layouts(
        &mut self,
        flows: &[(Vec<CellFlow>, Vec<SpannedGap>)],
        elems: &[Vec<usize>],
        band: &Range<usize>,
        widths: &[f64],
        pad: Pad,
        size: f64,
    ) -> Result<Vec<RowLayout>> {
        let mut layouts: Vec<RowLayout> = Vec::with_capacity(flows.len());
        for ((cells, spanned_gaps), elems) in flows.iter().zip(elems) {
            let mut cell_layouts = Vec::new();
            for (cell, &elem) in cells.iter().zip(elems) {
                let cell_end = cell.col + cell.col_span;
                if cell_end <= band.start || cell.col >= band.end {
                    continue;
                }
                let clipped_start = cell.col.max(band.start);
                let clipped_end = cell_end.min(band.end);
                let local_col = clipped_start - band.start;
                let local_span = clipped_end - clipped_start;
                let cell_pad = cell.resolved_pad(pad);
                let width: f64 = widths
                    .get(local_col..local_col + local_span)
                    .unwrap_or(&[])
                    .iter()
                    .sum();
                let (cell_lines, boxes) =
                    self.wrap_cell(cell, (width - cell_pad.x()).max(1.0), size)?;
                cell_layouts.push(CellLayout {
                    col: local_col,
                    span: local_span,
                    row_span: cell.row_span,
                    align: cell.align,
                    fill: cell.fill,
                    edges: cell.edges,
                    pad: cell_pad,
                    valign: cell.valign,
                    lines: cell_lines,
                    boxes,
                    elem: if cell.col < band.start {
                        REPEATED
                    } else {
                        elem
                    },
                });
            }
            let mut local_gaps = Vec::new();
            for g in spanned_gaps {
                let g_end = g.col + g.col_span;
                if g_end <= band.start || g.col >= band.end {
                    continue;
                }
                let cs = g.col.max(band.start);
                let ce = g_end.min(band.end);
                local_gaps.push(SpannedGap {
                    col: cs - band.start,
                    col_span: ce - cs,
                    rows_left: g.rows_left,
                    fill: g.fill,
                    edges: g.edges,
                });
            }
            layouts.push(RowLayout {
                cells: cell_layouts,
                spanned_gaps: local_gaps,
            });
        }
        Ok(layouts)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "table flow builder takes table style, geometry and build mode"
    )]
    pub(super) fn build_table_flows(
        &mut self,
        table: &'d Table,
        sections: &[Vec<(&'d Row, RowHeads)>],
        size: f64,
        pad: f64,
        table_w: f64,
        depth: usize,
        measure: bool,
    ) -> Result<BuiltTableFlows> {
        let mut flows: Vec<(Vec<CellFlow>, Vec<SpannedGap>)> = Vec::new();
        let mut columns = table.col_specs.len().min(MAX_TABLE_COLUMNS);
        let mut truncated_columns = table.col_specs.len() > MAX_TABLE_COLUMNS;
        let mut natural = vec![0.0f64; columns];
        let mut minimum = vec![0.0f64; columns];
        let mut spanned_metrics: Vec<(usize, usize, f64, f64)> = Vec::new();
        let table_rule = self.resolve_element_box_rule("table", &table.attr);
        let table_fill = table_rule.fill.flatten();
        let mut base_style = self.style(size);
        let mut table_text = DivTextStyle::of(&table_rule);
        table_text.font_size = None;
        self.apply_text_classes(&table.attr, &mut base_style);
        self.apply_text_style(&table_text, &mut base_style);
        let settings = self.s;
        let source = settings.source.table(table);
        let mut tree_row = 0;

        for section in sections {
            let sec_len = section.len();
            let mut active_spans: Vec<SpannedGap> = Vec::new();
            for (row_idx, &(row, heads)) in section.iter().enumerate() {
                tree_row += 1;
                self.ctx.check_deadline()?;
                let remaining_in_section = sec_len - row_idx;
                let max_occ = active_spans
                    .iter()
                    .map(|span| span.col + span.col_span)
                    .max()
                    .unwrap_or(0);
                let mut occupied_col = vec![false; max_occ];
                for span in &active_spans {
                    if let Some(slots) = occupied_col.get_mut(span.col..span.col + span.col_span) {
                        slots.fill(true);
                    }
                }

                let row_rule = self.resolve_element_box_rule("tr", &row.attr);
                let row_text = DivTextStyle::of(&row_rule);
                let mut col = 0usize;
                let mut cells = Vec::new();
                let mut new_spans = Vec::new();
                for (index, cell) in row.cells.iter().enumerate() {
                    while occupied_col.get(col).copied().unwrap_or(false) {
                        col += 1;
                    }
                    if col >= MAX_TABLE_COLUMNS {
                        truncated_columns = true;
                        break;
                    }
                    let requested_span =
                        usize::try_from(cell.col_span.max(1)).unwrap_or(usize::MAX);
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
                        .unwrap_or(usize::MAX)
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
                    let header = match self.s.html.cell_role(cell) {
                        Some(CellRole::Data) => None,
                        Some(CellRole::ColumnHeader) => Some(HeaderScope::Column),
                        Some(CellRole::RowHeader) => Some(HeaderScope::Row),
                        None => heads.scope(col),
                    };
                    let cell_tag = if header.is_some() { "th" } else { "td" };
                    let cell_rule = self.resolve_element_box_rule(cell_tag, &cell.attr);
                    let mut cell_style = base_style;
                    cell_style.bold = header.is_some() && source.is_none();
                    self.apply_text_classes(&row.attr, &mut cell_style);
                    self.apply_text_style(&row_text, &mut cell_style);
                    self.apply_text_classes(&cell.attr, &mut cell_style);
                    self.apply_text_style(&DivTextStyle::of(&cell_rule), &mut cell_style);
                    let cell_pad = cell_rule.pad;
                    let word = source.map(|source| source.cell(tree_row - 1, index));
                    let fill = cell_fill(&cell_rule, &row_rule, table_fill, header);
                    let fill = word.map_or(fill, |cell| cell.fill);
                    let word_valign = word.map_or(0.0, |cell| cell.valign);
                    let valign = css_valign(cell_rule.vertical_align).unwrap_or(word_valign);
                    let edges = css_edges(&cell_rule, cell_style.color)
                        .or_else(|| css_edges(&row_rule, cell_style.color))
                        .or_else(|| word.map(|cell| cell.edges));
                    let plain = word.map(|_| LineBox::plain(size, self.body_lh(), align));
                    let (pieces, mut paras) =
                        self.cell_flow(&cell.content, &cell_style, plain, depth, measure)?;
                    if let (Some(word), Some(last)) = (word, paras.last_mut()) {
                        last.line.after += word.tail;
                    }
                    let (nat_metric, min_metric, width_req) =
                        self.cell_metric(&pieces, size, align, &cell_rule, pad, table_w)?;
                    if col_span == 1 {
                        if let Some(slot) = natural.get_mut(col) {
                            let wanted = width_req.map_or(0.0, |req| req.max(nat_metric));
                            *slot = slot.max(nat_metric).max(wanted);
                        }
                        if let Some(slot) = minimum.get_mut(col) {
                            let wanted =
                                width_req.map_or(0.0, |req| req.min(nat_metric).max(min_metric));
                            *slot = slot.max(min_metric).max(wanted);
                        }
                    } else {
                        spanned_metrics.push((col, col_span, nat_metric, min_metric));
                    }
                    if row_span > 1 {
                        new_spans.push(SpannedGap {
                            col,
                            col_span,
                            rows_left: row_span - 1,
                            fill,
                            edges,
                        });
                    }
                    cells.push(CellFlow {
                        col,
                        col_span,
                        row_span,
                        align,
                        header,
                        fill,
                        edges,
                        pad: cell_pad,
                        valign,
                        pieces,
                        paras,
                    });
                    col += col_span;
                }
                if max_occ > columns {
                    columns = max_occ.min(MAX_TABLE_COLUMNS);
                    natural.resize(columns, 0.0);
                    minimum.resize(columns, 0.0);
                }
                flows.push((cells, active_spans.clone()));
                active_spans.retain_mut(|span| {
                    span.rows_left = span.rows_left.saturating_sub(1);
                    span.rows_left > 0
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

    fn cell_metric(
        &mut self,
        pieces: &[Piece],
        size: f64,
        align: Align,
        rule: &BoxRule,
        pad: f64,
        table_w: f64,
    ) -> Result<(f64, f64, Option<f64>)> {
        let config = self.table_cell_break_config(f64::INFINITY, size, align);
        let (cell_nat, cell_min) = knuth_plass::measure_cell_bounds(pieces, config, &mut self.ts)?;
        let pad_x = rule.pad[1].unwrap_or(pad) + rule.pad[3].unwrap_or(pad);
        let extra = pad_x - 2.0 * pad;
        let width = rule
            .width
            .and_then(|basis| basis.resolve(table_w))
            .map(|width| (width - 2.0 * pad).max(0.0));
        Ok((
            (cell_nat + extra).max(0.0),
            (cell_min + extra).max(0.0),
            width,
        ))
    }

    fn cell_flow(
        &mut self,
        blocks: &'d [Block],
        style: &RunStyle,
        plain: Option<LineBox>,
        depth: usize,
        measure: bool,
    ) -> Result<(Vec<Piece>, Vec<WordPara>)> {
        let (mut pieces, mut paras) = (Vec::new(), Vec::new());
        match plain {
            Some(plain) => self.word_flow(
                blocks,
                style,
                plain,
                depth,
                measure,
                (&mut pieces, &mut paras),
            )?,
            None => {
                self.flow_into(blocks, style, depth, &mut pieces, measure)?;
            }
        }
        Ok((pieces, paras))
    }

    /// Adds the paragraphs of a Word cell to `out`. The paragraphs of a list
    /// and of a block quote, which the reader makes from an indent, keep their
    /// own formats.
    fn word_flow(
        &mut self,
        blocks: &'d [Block],
        style: &RunStyle,
        plain: LineBox,
        depth: usize,
        measure: bool,
        out: (&mut Vec<Piece>, &mut Vec<WordPara>),
    ) -> Result<()> {
        let source = &self.s.source;
        let (pieces, paras) = out;
        let has_label = |item: &Vec<Block>| {
            let first = item.first();
            first.is_some_and(|first| source.label(first).is_some())
        };
        let mut pending_anchors = Vec::new();
        for block in blocks {
            let parts: Vec<&[Block]> = match block {
                Block::BlockQuote(blocks) if blocks.iter().any(|b| source.block(b).is_some()) => {
                    vec![blocks]
                }
                Block::BulletList(items) if items.iter().any(has_label) => {
                    items.iter().map(Vec::as_slice).collect()
                }
                Block::OrderedList(list) if list.1.iter().any(has_label) => {
                    list.1.iter().map(Vec::as_slice).collect()
                }
                _ => Vec::new(),
            };
            if !parts.is_empty() && depth < self.max_depth {
                for part in parts {
                    self.word_flow(part, style, plain, depth + 1, measure, (pieces, paras))?;
                }
                continue;
            }
            let mark = pieces.len();
            if !paras.is_empty() {
                pieces.push(Piece::Break);
            }
            let mut format = source.block(block).copied();
            let style = match format {
                Some(format) => &self.para_style(format.size, Some(format)),
                None => style,
            };
            let label_at = format.map_or(0.0, |format| format.first_line);
            self.label_indent(format.as_mut(), block, style)?;
            let label = pieces.len();
            if let Some(text) = source.label(block) {
                self.words(pieces, &text.text, style)?;
                pieces.push(Piece::Space(self.ts.intern(style)?));
            }
            let start = pieces.len();
            pieces.append(&mut pending_anchors);
            let block_start = pieces.len();
            let block_emitted =
                self.flow_into(slice::from_ref(block), style, depth, pieces, measure)?;
            free_pictures(block, pieces.get_mut(block_start..).unwrap_or_default());
            if !block_emitted || pieces.len() == block_start {
                if let Some(prev) = paras.last_mut()
                    && prev.pieces.end == mark
                {
                    pieces.drain(mark..start);
                    prev.pieces.end = pieces.len();
                } else {
                    pending_anchors.extend(pieces.drain(start..));
                    pieces.truncate(mark);
                }
                continue;
            }
            let mut line = format.map_or(plain, |f| LineBox {
                before: f.before,
                after: f.after,
                start: f.start,
                end: f.end,
                ..LineBox::plain(f.size, f.line_height(), f.align)
            });
            line.before += source
                .lead(block)
                .iter()
                .map(BlankLine::height)
                .sum::<f64>();
            paras.push(WordPara {
                label: label..start,
                label_at,
                first: format.map_or(0.0, |format| format.first_line),
                pieces: start..pieces.len(),
                line,
            });
        }
        if !pending_anchors.is_empty() {
            if let Some(prev) = paras.last_mut()
                && prev.pieces.end == pieces.len()
            {
                pieces.append(&mut pending_anchors);
                prev.pieces.end = pieces.len();
            } else {
                let start = pieces.len();
                pieces.append(&mut pending_anchors);
                paras.push(WordPara {
                    label: start..start,
                    label_at: 0.0,
                    first: 0.0,
                    pieces: start..pieces.len(),
                    line: plain,
                });
            }
        }
        Ok(())
    }

    fn wrap_cell(
        &mut self,
        cell: &CellFlow,
        w: f64,
        size: f64,
    ) -> Result<(Vec<Line>, Vec<LineBox>)> {
        let dir = paragraph_base_direction(&cell.pieces, self.effective_dir());
        if cell.paras.is_empty() {
            let lines = self.wrap_table_cell(&cell.pieces, w, size, cell.align, dir)?;
            return Ok((lines, Vec::new()));
        }
        let (mut lines, mut boxes) = (Vec::new(), Vec::new());
        for para in &cell.paras {
            let (start, width) = indented(para.line.start, para.line.end, w);
            let width = width.min(w);
            let mut line_box = LineBox {
                start,
                end: w - start - width,
                ..para.line
            };
            let (size, align) = (line_box.size, line_box.align);
            let label = cell.pieces.get(para.label.clone()).unwrap_or_default();
            if !label.is_empty()
                && let label = self.wrap_table_cell(label, f64::INFINITY, size, Align::Left, dir)?
                && let Some(label) = label.into_iter().next()
            {
                lines.push(label);
                boxes.push(LineBox {
                    start: start + para.label_at,
                    label: true,
                    align: Align::Left,
                    ..line_box
                });
                line_box.before = 0.0;
            }
            let pieces = cell.pieces.get(para.pieces.clone()).unwrap_or_default();
            let wrapped = self.wrap_cell_para(pieces, width, para.first, size, align, dir)?;
            let last = wrapped.len().saturating_sub(1);
            for (k, line) in wrapped.into_iter().enumerate() {
                lines.push(line);
                boxes.push(LineBox {
                    before: if k == 0 { line_box.before } else { 0.0 },
                    after: if k == last { line_box.after } else { 0.0 },
                    ..line_box
                });
            }
        }
        Ok((lines, boxes))
    }

    pub(super) fn cell_height(
        &mut self,
        cell: &CellFlow,
        w: f64,
        size: f64,
        lh: f64,
    ) -> Result<f64> {
        let (lines, boxes) = self.wrap_cell(cell, w, size)?;
        Ok(if boxes.is_empty() {
            lines.len() as f64 * lh
        } else {
            boxes.iter().map(LineBox::height).sum()
        })
    }
}

/// Lets each picture of a Word cell that states its size keep that size. The
/// picture stands on the baseline of its line.
fn free_pictures(block: &Block, pieces: &mut [Piece]) {
    let mut pictures = pieces.iter_mut().filter_map(|piece| match piece {
        Piece::Image(image) => Some(image),
        _ => None,
    });
    query_inlines(block, |inline| {
        if let Inline::Image(image) = inline
            && let Some(piece) = pictures.next()
            && has_size(&image.0)
        {
            piece.baseline.get_or_insert(0.0);
        }
    });
}

fn has_size(attr: &Attr) -> bool {
    let mut keys = attr.attributes.iter().map(|(key, _)| key);
    keys.any(|key| key == "width" || key == "height")
}
