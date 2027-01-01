//! Stretched delimiters, `\\left ... \\right`, and tables.

use super::style::{Atom, Ctx, Level, variant_font};
use super::{Layout, append, join};
use crate::render::{self, Unsupported};
use crate::svg::boxes::{Elem, Font, LayoutBox};
use crate::svg::metrics::MathFont;
use crate::svg::shapes;
use crate::tree::{Aligns, Class, Exp, Row};

/// The column alignment of column `i`, and whether the column has no
/// padding on that side. The rule is the rule of the MathML writer.
fn column_align(
    aligns: &Aligns,
    i: usize,
    columns: usize,
    first_row: usize,
) -> (&'static str, bool) {
    match aligns {
        Aligns::All(align) => (align, false),
        Aligns::FirstRow(align) if i < first_row => (align, false),
        Aligns::FirstRow(_) => ("center", false),
        Aligns::Pairs if i.is_multiple_of(2) => ("right", columns.is_multiple_of(2)),
        Aligns::Pairs => ("left", columns.is_multiple_of(2)),
        Aligns::Cycle(turns) => (
            turns
                .get(i % turns.len().max(1))
                .copied()
                .unwrap_or("center"),
            false,
        ),
        Aligns::Columns(list) => list.get(i).copied().unwrap_or(("center", false)),
    }
}

impl Layout<'_> {
    pub(super) fn fenced(
        &mut self,
        open: Option<&str>,
        body: &[Exp],
        close: Option<&str>,
        ctx: Ctx,
    ) -> Result<LayoutBox, Unsupported> {
        let s = ctx.s();
        let classes = render::classes(body);
        // `\middle` takes the size of the other items, so it waits.
        let mut boxes = Vec::with_capacity(body.len());
        for (exp, class) in body.iter().zip(&classes) {
            boxes.push(match exp {
                Exp::Middle(_) => None,
                exp => Some(self.exp(exp, *class, ctx)?),
            });
        }
        let (mut ascent, mut descent) = (0.0_f64, 0.0_f64);
        for b in boxes.iter().flatten() {
            ascent = ascent.max(b.ascent);
            descent = descent.max(b.descent);
        }
        let axis = ctx.axis();
        let half = (ascent - axis).max(descent + axis);
        let height = (2.0 * half * 0.901).max(2.0 * half - 0.5 * s);
        let mut filled = Vec::with_capacity(body.len());
        for (exp, b) in body.iter().zip(boxes) {
            filled.push(match (exp, b) {
                (_, Some(b)) => b,
                (Exp::Middle(text), None) => self.delimiter(text, height, ctx)?,
                (_, None) => LayoutBox::default(),
            });
        }
        let inner = join(body, &classes, filled, None, ctx);
        let mut out = match open {
            Some(text) => self.delimiter(text, height, ctx)?,
            None => LayoutBox::space(0.12 * s),
        };
        append(&mut out, inner);
        let close = match close {
            Some(text) => self.delimiter(text, height, ctx)?,
            None => LayoutBox::space(0.12 * s),
        };
        append(&mut out, close);
        Ok(out)
    }

    /// A delimiter with the total `height`, centred on the axis. A small
    /// height gives the plain glyph.
    pub(super) fn delimiter(
        &mut self,
        text: &str,
        height: f64,
        ctx: Ctx,
    ) -> Result<LayoutBox, Unsupported> {
        let s = ctx.s();
        let other = ctx.alphabet.map(|a| a.other());
        if height <= 1.05 * s || !height.is_finite() {
            return self.glyph(text, other, false, s);
        }
        let top = -ctx.axis() - height / 2.0;
        let bottom = top + height;
        if let Some(shape) = shapes::delimiter(text, top, bottom, s) {
            self.emit(shape.elems.len())?;
            return Ok(shape);
        }
        // No vector form: stretch the glyph to the height.
        let (font, math_font, pairs) =
            other.map_or((Font::default(), MathFont::Roman, &[][..]), variant_font);
        let rendered: String = text
            .chars()
            .map(|c| render::variant_char(pairs, c))
            .collect();
        let m = self.metrics.measure(math_font, &rendered, s);
        let natural = (m.ascent + m.descent).max(0.1 * s);
        let stretch = (height / natural).clamp(1.0, 1000.0);
        let width = m.width;
        let mut out = LayoutBox {
            width,
            ascent: -top,
            descent: bottom,
            elems: Vec::new(),
        };
        if !rendered.is_empty() {
            self.emit(1)?;
            out.elems.push(Elem::Text {
                x: width / 2.0,
                y: top + m.ascent * stretch,
                width,
                size: s,
                stretch,
                font,
                math_font,
                text: rendered,
            });
        }
        Ok(out)
    }

    pub(super) fn sized(
        &mut self,
        percent: &str,
        delimiter: &Exp,
        ctx: Ctx,
    ) -> Result<LayoutBox, Unsupported> {
        let Exp::Sym(_, text) = delimiter else {
            return self.exp(delimiter, Class::Ord, ctx);
        };
        let factor = percent
            .trim_end_matches('%')
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .unwrap_or(100.0)
            / 100.0;
        self.delimiter(text, factor.clamp(0.0, 10.0) * ctx.s(), ctx)
    }

    pub(super) fn table(
        &mut self,
        aligns: &Aligns,
        rows: &[Row],
        ctx: Ctx,
    ) -> Result<LayoutBox, Unsupported> {
        let s = ctx.s();
        // A table resets display style, as `<mtable>` does.
        let cell_ctx = if ctx.level == Level::Display {
            ctx.at(Level::Text)
        } else {
            ctx
        };
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        let first_row = rows.first().map_or(0, Vec::len);
        let mut grid = Vec::with_capacity(rows.len());
        for row in rows {
            let mut cells = Vec::with_capacity(row.len());
            for (i, cell) in row.iter().enumerate() {
                // In `aligned`, a relation at the start of a left column
                // keeps its space, as if an empty item came before it.
                let lead = (*aligns == Aligns::Pairs && !i.is_multiple_of(2)).then_some(Atom::Ord);
                cells.push(self.list_after(cell, lead, cell_ctx)?);
            }
            grid.push(cells);
        }
        // Half the column gap on each side of a column, except on a side
        // with no padding.
        let half = 0.5 * s;
        // The place, the width and the alignment of each column.
        let mut places = Vec::with_capacity(columns);
        let mut x = 0.0;
        let mut previous: Option<(&str, bool)> = None;
        for column in 0..columns {
            let (align, tight) = column_align(aligns, column, columns, first_row);
            let mut width = 0.0_f64;
            for row in &grid {
                if let Some(cell) = row.get(column) {
                    width = width.max(cell.width);
                }
            }
            if let Some((prev_align, prev_tight)) = previous {
                let right_pad = if prev_tight && prev_align == "right" {
                    0.0
                } else {
                    half
                };
                let left_pad = if tight && align == "left" { 0.0 } else { half };
                x += right_pad + left_pad;
            }
            places.push((x, width, align));
            x += width;
            previous = Some((align, tight));
        }
        let width = x;
        let row_gap = 0.15 * s;
        let mut extents = Vec::with_capacity(grid.len());
        let mut total = 0.0;
        for row in &grid {
            let (mut ascent, mut descent) = (0.7 * s, 0.3 * s);
            for cell in row {
                ascent = cell.ascent.max(ascent);
                descent = cell.descent.max(descent);
            }
            total += ascent + descent;
            extents.push((ascent, descent));
        }
        total += row_gap * grid.len().saturating_sub(1) as f64;
        let top = -ctx.axis() - total / 2.0;
        let mut out = LayoutBox {
            width,
            ascent: -top,
            descent: top + total,
            elems: Vec::new(),
        };
        let mut y = top;
        for (row, (ascent, descent)) in grid.into_iter().zip(extents) {
            let baseline = y + ascent;
            for (cell, &(column_x, column_width, align)) in row.into_iter().zip(&places) {
                let free = column_width - cell.width;
                let offset = match align {
                    "left" => 0.0,
                    "right" => free,
                    _ => free / 2.0,
                };
                out.put(cell, column_x + offset, baseline);
            }
            y = baseline + descent + row_gap;
        }
        Ok(out)
    }
}
