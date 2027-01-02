//! The cells of simple and pipe tables.

use weavon_layout::sink::TapeEvent;
use weavon_layout::{chomp, literal, nowrap};

use super::*;

enum CellText {
    /// One line without spaces at its ends, and its width.
    Line(String, usize),
    Doc(Doc),
}

impl CellText {
    fn new(tape: &Tape) -> Self {
        let mut line = String::with_capacity(tape.text_len() + tape.event_len());
        let mut width = 0isize;
        let mut one_line = true;
        let mut ended = false;
        let mut after_space = false;
        tape.for_each_event(|event| match event {
            TapeEvent::Text(text, text_width) => {
                one_line &= !ended;
                after_space = false;
                line.push_str(text);
                width = width.wrapping_add(text_width);
            }
            TapeEvent::Space => {
                // The layout drops a space after text without width.
                one_line &= !ended && !after_space && width != 0;
                after_space = true;
                line.push(' ');
                width = width.wrapping_add(1);
            }
            TapeEvent::Cr | TapeEvent::NewLine | TapeEvent::Blank(_) => ended = true,
            _ => one_line = false,
        });
        match usize::try_from(width) {
            Ok(width)
                if one_line
                    && (width > 0 || !ended && line.is_empty())
                    && line.trim().len() == line.len()
                    && real_length(&line) == width
                    // A combining mark has a width only at the start of a line.
                    && (line.is_ascii() || real_length(&format!(" {line}")) == width + 1) =>
            {
                CellText::Line(line, width)
            }
            _ => CellText::Doc(tape_to_doc(tape)),
        }
    }

    fn is_empty(&self) -> bool {
        match self {
            CellText::Line(line, _) => line.is_empty(),
            CellText::Doc(doc) => doc.is_empty(),
        }
    }

    /// The width with the spaces that the renderer trims.
    fn width(&self) -> usize {
        match self {
            CellText::Line(_, width) => *width,
            CellText::Doc(doc) => doc.offset(),
        }
    }

    fn doc(&self) -> Doc {
        match self {
            CellText::Line(line, _) => literal(line.as_str()),
            CellText::Doc(doc) => doc.clone(),
        }
    }
}

/// Adds the cells of a row to `row`, each aligned in its column with `pad`
/// spaces on each side, or returns `None` when a cell is not one line. The
/// result is the number of spaces to add when text follows the last cell.
#[cfg_attr(weavon_dist, optimize(speed))]
fn join_cells(
    g: &Grid<'_>,
    widths: Option<&[usize]>,
    cells: &[CellText],
    pad: usize,
    separator: char,
    row: &mut String,
) -> Option<usize> {
    let mut after = 0;
    for index in 0..g.aligns.len() {
        if index > 0 {
            row.extend(std::iter::repeat_n(' ', after));
            row.push(separator);
        }
        let (line, width) = match cells.get(index) {
            Some(CellText::Line(line, width)) => (line.as_str(), *width),
            Some(CellText::Doc(_)) => return None,
            None => ("", 0),
        };
        let gap = widths
            .and_then(|widths| widths.get(index))
            .map_or(0, |column| column.saturating_sub(width));
        let left = match g.aligns.get(index) {
            _ if pad == 0 && line.is_empty() => 0,
            Some(Alignment::AlignRight) => gap,
            Some(Alignment::AlignCenter) => gap / 2,
            _ => 0,
        };
        row.extend(std::iter::repeat_n(' ', pad + left));
        row.push_str(line);
        after = pad + gap - left;
    }
    Some(after)
}

impl W<'_> {
    pub(super) fn simple_table(&mut self, g: &Grid<'_>) -> Result<()> {
        let mut cells = self.cells(g, CellText::new)?;
        cells.0 = cells.0.filter(|head| !head.iter().all(CellText::is_empty));
        let columns = g.aligns.len();
        let widths: Vec<usize> = Self::natural_widths(&cells.0, &cells.1, columns, CellText::width)
            .iter()
            .map(|w| w + 2)
            .collect();
        let dashes: String = widths
            .iter()
            .map(|w| "-".repeat(*w))
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(head) = &cells.0 {
            self.simple_row(g, &widths, head);
        }
        self.out.text(&dashes);
        self.out.cr();
        for row in &cells.1 {
            self.step()?;
            self.simple_row(g, &widths, row);
        }
        if cells.0.is_none() {
            self.out.text(&dashes);
            self.out.cr();
        }
        Ok(())
    }

    fn simple_row(&mut self, g: &Grid<'_>, widths: &[usize], cells: &[CellText]) {
        let mut row = String::new();
        match join_cells(g, Some(widths), cells, 0, ' ', &mut row) {
            Some(_) => {
                if !row.is_empty() {
                    let width = widths.iter().sum::<usize>() + widths.len() - 1;
                    self.out.text_sized(&row, width);
                }
                self.out.cr();
            }
            None => {
                let docs: Vec<Doc> = cells.iter().map(CellText::doc).collect();
                self.aligned_row(g, widths, &docs);
            }
        }
    }

    pub(super) fn pipe_lines(&mut self, g: &Grid<'_>) -> Result<Vec<Text>> {
        let cells = self.cells(g, CellText::new)?;
        let columns = g.aligns.len();
        let natural: Vec<usize> =
            Self::natural_widths(&cells.0, &cells.1, columns, CellText::width)
                .iter()
                .map(|w| (*w).max(3))
                .collect();
        let line_cols = crate::run_length(self.opts.columns);
        let natural_sum: usize = natural.iter().sum();
        let padded = natural_sum <= line_cols;
        let has_rel = !matches!(
            self.variant,
            crate::Variant::Commonmark | crate::Variant::Markua
        ) && g.widths.iter().any(|w| *w > 0.0);
        let sep_widths: Vec<usize> =
            if has_rel && natural_sum.saturating_add(columns + 1) > line_cols {
                let room = self
                    .opts
                    .columns
                    .saturating_sub(i64::try_from(columns).unwrap_or(i64::MAX))
                    .saturating_sub(1);
                g.widths
                    .iter()
                    .map(|w| {
                        let chars = (room as f64 * w).floor();
                        if chars.is_finite() && chars > 0.0 {
                            (chars as usize).min(crate::MAX_RUN)
                        } else {
                            0
                        }
                    })
                    .collect()
            } else if padded {
                natural.clone()
            } else {
                vec![2; columns]
            };
        let align_of = |index: usize| {
            g.aligns
                .get(index)
                .copied()
                .unwrap_or(Alignment::AlignDefault)
        };
        let mut sep = if columns == 0 {
            text_from("||")
        } else {
            text_from("|")
        };
        for (index, width) in sep_widths.iter().enumerate() {
            let cell = match align_of(index) {
                Alignment::AlignLeft => weavon_ast::join_text!(":", "-".repeat(width + 1)),
                Alignment::AlignRight => weavon_ast::join_text!("-".repeat(width + 1), ":"),
                Alignment::AlignCenter => weavon_ast::join_text!(":", "-".repeat(*width), ":"),
                Alignment::AlignDefault => "-".repeat(width + 2),
            };
            sep.push_str(&cell);
            sep.push('|');
        }
        if padded {
            self.check_table_size(natural_sum, cells.1.len())?;
        }
        let widths = padded.then_some(natural.as_slice());
        let empty_head = Vec::new();
        let head = cells.0.as_ref().unwrap_or(&empty_head);
        let mut lines = vec![pipe_row(g, widths, head), sep];
        for row in &cells.1 {
            lines.push(pipe_row(g, widths, row));
        }
        Ok(lines)
    }
}

fn pipe_row(g: &Grid<'_>, widths: Option<&[usize]>, cells: &[CellText]) -> Text {
    let mut line = String::from("|");
    if let Some(after) = join_cells(g, widths, cells, 1, '|', &mut line) {
        line.extend(std::iter::repeat_n(' ', after));
        line.push('|');
        return line.into_text();
    }
    let mut row = literal("|");
    for (index, align) in g.aligns.iter().enumerate() {
        let cell = chomp(cells.get(index).map_or_else(empty, CellText::doc));
        let column = widths.and_then(|widths| widths.get(index));
        row += match (column, align) {
            (None, _) => literal(" ") + nowrap(cell) + literal(" "),
            (Some(width), Alignment::AlignRight) => rblock(width + 2, cell + literal(" ")),
            (Some(width), Alignment::AlignCenter) => {
                cblock(width + 2, literal(" ") + cell + literal(" "))
            }
            (Some(width), _) => lblock(width + 2, literal(" ") + cell + literal(" ")),
        };
        if column.is_some() {
            row += vfill("");
        }
        row += literal("|");
    }
    row.render(None).into_text()
}
