//! Cell grid and ANSI encoder for Folio and Purl.

use std::fmt::{self, Write as _};

/// Quadrant block characters indexed by a 4-bit mask:
/// bit 0 top-left, bit 1 top-right, bit 2 bottom-left, bit 3 bottom-right.
pub const QUADS: [char; 16] = [
    ' ', '▘', '▝', '▀', '▖', '▌', '▞', '▛', '▗', '▚', '▐', '▜', '▄', '▙', '▟', '█',
];

/// Fixed palette of the three greys used by Folio and Purl.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Colour {
    /// Paper white (`#FAFAFA`).
    Paper,
    /// Ink black (`#080808`).
    Ink,
    /// Fold grey (`#707070`).
    Fold,
}

impl Colour {
    /// RGB triple for this colour.
    #[must_use]
    pub const fn rgb(self) -> (u8, u8, u8) {
        match self {
            Self::Paper => (250, 250, 250),
            Self::Ink => (8, 8, 8),
            Self::Fold => (112, 112, 112),
        }
    }

    /// 256-colour palette index for this colour.
    #[must_use]
    pub const fn index_256(self) -> u8 {
        match self {
            Self::Paper => 231,
            Self::Ink => 232,
            Self::Fold => 242,
        }
    }

    /// 16-colour ANSI SGR foreground parameter for this colour.
    #[must_use]
    pub const fn ansi_16_fg(self) -> u8 {
        match self {
            Self::Paper => 97,
            Self::Ink => 30,
            Self::Fold => 90,
        }
    }

    fn write_sgr(self, out: &mut String, background: bool, depth: ColorDepth) {
        match depth {
            ColorDepth::Color16 => {
                let code = self.ansi_16_fg() + if background { 10 } else { 0 };
                let _ = write!(out, "{code}");
            }
            ColorDepth::Color256 => {
                let prefix = if background { "48;5;" } else { "38;5;" };
                let _ = write!(out, "{prefix}{}", self.index_256());
            }
            ColorDepth::TrueColor => {
                let prefix = if background { "48;2;" } else { "38;2;" };
                let (r, g, b) = self.rgb();
                let _ = write!(out, "{prefix}{r};{g};{b}");
            }
        }
    }
}

/// Colour depth supported by the destination terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorDepth {
    /// 24-bit RGB colour (`38;2;r;g;b`).
    TrueColor,
    /// 256-colour palette (`38;5;n` with indices 231, 232, 242).
    Color256,
    /// 16-colour ANSI palette (97, 30, 90 for foreground; +10 for background).
    Color16,
}

/// Visual style of a single terminal cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Style {
    /// Foreground colour, or `None` for the terminal default.
    pub fg: Option<Colour>,
    /// Background colour, or `None` for the terminal default.
    pub bg: Option<Colour>,
    /// Bold text attribute.
    pub bold: bool,
    /// Faint (dim) text attribute.
    pub faint: bool,
}

impl Style {
    /// Default unstyled terminal cell.
    pub const PLAIN: Self = Self {
        fg: None,
        bg: None,
        bold: false,
        faint: false,
    };

    /// Returns `true` when no foreground, background, bold, or faint attributes are set.
    #[must_use]
    pub const fn is_plain(self) -> bool {
        self.fg.is_none() && self.bg.is_none() && !self.bold && !self.faint
    }

    fn write_sgr(self, out: &mut String, depth: ColorDepth) {
        out.push_str("\x1b[0");
        if self.bold {
            out.push_str(";1");
        }
        if self.faint {
            out.push_str(";2");
        }
        if let Some(fg) = self.fg {
            out.push(';');
            fg.write_sgr(out, false, depth);
        }
        if let Some(bg) = self.bg {
            out.push(';');
            bg.write_sgr(out, true, depth);
        }
        out.push('m');
    }
}

/// One cell on a [`Canvas`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Cell {
    /// Display glyph.
    pub ch: char,
    /// Cell style.
    pub style: Style,
}

impl Cell {
    /// Blank unstyled cell.
    pub const PLAIN: Self = Self {
        ch: ' ',
        style: Style::PLAIN,
    };
}

impl Default for Cell {
    fn default() -> Self {
        Self::PLAIN
    }
}

/// Error returned when a write targets coordinates outside a [`Canvas`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasError {
    /// Attempted to place a character outside the canvas bounds.
    OutOfBounds {
        /// Character that did not fit.
        ch: char,
        /// Target column.
        x: isize,
        /// Target row.
        y: isize,
        /// Canvas width in columns.
        cols: usize,
        /// Canvas height in rows.
        rows: usize,
    },
}

impl fmt::Display for CanvasError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::OutOfBounds {
                ch,
                x,
                y,
                cols,
                rows,
            } => write!(f, "{ch:?} leaves the {cols}x{rows} canvas at {x},{y}"),
        }
    }
}

impl std::error::Error for CanvasError {}

/// Character cell grid that rejects out-of-bounds writes and encodes ANSI rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Canvas {
    cols: usize,
    rows: usize,
    cells: Vec<Cell>,
}

impl Canvas {
    /// Creates an empty canvas filled with [`Cell::PLAIN`].
    #[must_use]
    pub fn new(cols: usize, rows: usize) -> Self {
        Self {
            cols,
            rows,
            cells: vec![Cell::PLAIN; cols.saturating_mul(rows)],
        }
    }

    /// Width in terminal columns.
    #[must_use]
    pub const fn cols(&self) -> usize {
        self.cols
    }

    /// Height in terminal rows.
    #[must_use]
    pub const fn rows(&self) -> usize {
        self.rows
    }

    /// Returns the cell at `(x, y)` if inside bounds.
    #[must_use]
    pub fn get(&self, x: usize, y: usize) -> Option<Cell> {
        if x < self.cols && y < self.rows {
            self.cells.get(y * self.cols + x).copied()
        } else {
            None
        }
    }

    /// Writes a single cell at `(x, y)`, returning [`CanvasError::OutOfBounds`] if outside bounds.
    pub fn put(&mut self, x: isize, y: isize, ch: char, style: Style) -> Result<(), CanvasError> {
        let Ok(ux) = usize::try_from(x) else {
            return Err(CanvasError::OutOfBounds {
                ch,
                x,
                y,
                cols: self.cols,
                rows: self.rows,
            });
        };
        let Ok(uy) = usize::try_from(y) else {
            return Err(CanvasError::OutOfBounds {
                ch,
                x,
                y,
                cols: self.cols,
                rows: self.rows,
            });
        };
        if ux >= self.cols || uy >= self.rows {
            return Err(CanvasError::OutOfBounds {
                ch,
                x,
                y,
                cols: self.cols,
                rows: self.rows,
            });
        }
        if let Some(slot) = self.cells.get_mut(uy * self.cols + ux) {
            *slot = Cell { ch, style };
            Ok(())
        } else {
            Err(CanvasError::OutOfBounds {
                ch,
                x,
                y,
                cols: self.cols,
                rows: self.rows,
            })
        }
    }

    /// Writes a string horizontally starting at `(x, y)` and returns the column after it.
    pub fn text(
        &mut self,
        x: isize,
        y: isize,
        text: &str,
        style: Style,
    ) -> Result<isize, CanvasError> {
        let mut col = x;
        for ch in text.chars() {
            self.put(col, y, ch, style)?;
            col += 1;
        }
        Ok(col)
    }

    /// Encodes each row as an ANSI string at the given [`ColorDepth`].
    #[must_use]
    pub fn lines(&self, depth: ColorDepth) -> Vec<String> {
        let mut lines = Vec::with_capacity(self.rows);
        for r in 0..self.rows {
            let row = &self.cells[r * self.cols..(r + 1) * self.cols];
            let end = row
                .iter()
                .enumerate()
                .rev()
                .find(|(_, c)| c.ch != ' ' || c.style.bg.is_some())
                .map_or(0, |(i, _)| i + 1);
            let mut out = String::new();
            let mut last: Option<Style> = None;
            for cell in &row[..end] {
                if last != Some(cell.style) {
                    cell.style.write_sgr(&mut out, depth);
                    last = Some(cell.style);
                }
                out.push(cell.ch);
            }
            if let Some(style) = last
                && !style.is_plain()
            {
                out.push_str("\x1b[0m");
            }
            lines.push(out);
        }
        lines
    }

    /// Encodes the full canvas as newline-terminated 24-bit ANSI text.
    #[must_use]
    pub fn ansi(&self) -> String {
        let mut out = self.lines(ColorDepth::TrueColor).join("\n");
        out.push('\n');
        out
    }
}
