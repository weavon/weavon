//! The height of a line, the place of its baseline and the space between two
//! paragraphs, as Word for Windows sets them.
//!
//! The rules come from the baselines in PDF files that Word exported.
//! `tests/word_leading.rs` compares the results with some of those baselines,
//! and `tools/measure_word_pdf.py` compares the rules with a folder of files.

use std::num::NonZeroU16;

use crate::sfnt::FontMetrics;

fn nonnegative(value: f64) -> f64 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

const POINTS_PER_INCH: f64 = 72.0;
/// The part of an exact line height that is above the baseline.
const EXACT_ABOVE: f64 = 0.8;
/// The space of `w:beforeAutospacing` and `w:afterAutospacing`, in points.
const AUTO_SPACE: f64 = 14.0;
/// [`AUTO_SPACE`] with `w:doNotUseHTMLParagraphAutoSpacing`.
const FIXED_AUTO_SPACE: f64 = 5.0;

/// The settings of `w:compat` in `settings.xml` that change vertical layout.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Compat {
    /// `w:noLeading`: a line does not get the external leading of its font.
    pub no_leading: bool,
    /// `w:usePrinterMetrics`: the resolution of the printer in dots per inch.
    /// The ascent, the descent and the leading then have a whole number of
    /// dots. Use `None` when the setting is off, when no printer is known, and
    /// for the layout of a PDF export, which does not round.
    pub printer_dpi: Option<NonZeroU16>,
    /// `w:doNotUseHTMLParagraphAutoSpacing`: the space after a paragraph and
    /// the space before the next one add up. Word otherwise uses the larger.
    pub no_html_spacing: bool,
}

/// The parts of a single-spaced line of one font, in font units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineMetrics {
    /// The units in one em. The scale must be positive.
    ///
    /// ```compile_fail,E0308
    /// fn clear_scale(line: &mut weavon_office_metrics::LineMetrics) {
    ///     line.units_per_em = 0;
    /// }
    /// ```
    pub units_per_em: NonZeroU16,
    /// The height above the baseline without the external leading.
    pub ascent: i32,
    /// The height below the baseline, as a positive number.
    pub descent: i32,
    /// The external leading, which Word puts above the text.
    pub leading: i32,
}

impl LineMetrics {
    /// The parts of a line of `font`.
    ///
    /// A font that sets `USE_TYPO_METRICS` gives its `sTypo` values. A
    /// different font gives its `usWin` values, and the external leading is
    /// the part of the `hhea` line height that the `usWin` values do not
    /// cover. A font without `usWin` values gives its `hhea` values.
    pub fn of(font: &FontMetrics<'_>) -> Self {
        let hhea = font.hhea;
        let line = |ascent: i32, descent: i32, leading: i32| Self {
            units_per_em: font.units_per_em,
            ascent: ascent.max(0),
            descent: descent.max(0),
            leading: leading.max(0),
        };
        let signed = |ascender: i16, descender: i16, gap: i16| {
            line(ascender.into(), -i32::from(descender), gap.into())
        };
        match font.os2 {
            Some(os2) if os2.uses_typo_metrics() => {
                signed(os2.typo_ascender, os2.typo_descender, os2.typo_line_gap)
            }
            Some(os2) if (os2.win_ascent, os2.win_descent) != (0, 0) => {
                let (ascent, descent) = (os2.win_ascent.into(), os2.win_descent.into());
                let hhea_height =
                    i32::from(hhea.ascender) - i32::from(hhea.descender) + i32::from(hhea.line_gap);
                line(ascent, descent, hhea_height - (ascent + descent))
            }
            _ => signed(hhea.ascender, hhea.descender, hhea.line_gap),
        }
    }

    /// The height of a single-spaced line in font units. Negative parts count as zero.
    pub const fn height(&self) -> i64 {
        const fn part(units: i32) -> i64 {
            if units > 0 { units as i64 } else { 0 }
        }
        part(self.ascent) + part(self.descent) + part(self.leading)
    }

    /// A single-spaced line of text with the font size `size`. Superscript and
    /// subscript text has the box of its size before the reduction.
    /// Negative and non-finite sizes give an empty box.
    pub fn line_box(&self, size: f64, compat: &Compat) -> LineBox {
        let size = nonnegative(size);
        let points = |units: i32| {
            let em = f64::from(units.max(0)) / f64::from(self.units_per_em.get());
            let points = (em * size).min(f64::MAX);
            let Some(dpi) = compat.printer_dpi else {
                return points;
            };
            let dots_per_point = f64::from(dpi.get()) / POINTS_PER_INCH;
            let dots = points * dots_per_point;
            if dots.is_finite() {
                (dots.round() / dots_per_point).min(f64::MAX)
            } else {
                points
            }
        };
        let leading = if compat.no_leading { 0 } else { self.leading };
        LineBox {
            above: (points(self.ascent) + points(leading)).min(f64::MAX),
            below: points(self.descent),
        }
    }
}

/// The value of `w:line` and `w:lineRule`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum LineSpacing {
    /// The height of the text.
    #[default]
    Single,
    /// A multiple of the height of the text. `w:line="276"` is 1.15.
    Multiple(f64),
    /// This height in points, also when the text is higher.
    Exact(f64),
    /// This height in points, or the height of the text when it is higher.
    AtLeast(f64),
}

/// The space that a line takes above and below its baseline, in points.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LineBox {
    /// The height above the baseline.
    pub above: f64,
    /// The height below the baseline.
    pub below: f64,
}

impl LineBox {
    /// The height of the line, limited to the largest finite value.
    pub fn height(self) -> f64 {
        (nonnegative(self.above) + nonnegative(self.below)).min(f64::MAX)
    }

    /// The box of a line that has the text of both boxes on one baseline.
    #[must_use]
    pub fn union(self, other: Self) -> Self {
        Self {
            above: self.above.max(other.above),
            below: self.below.max(other.below),
        }
    }

    /// The box of a single-spaced line after Word applies `spacing`.
    ///
    /// - A multiple above 1 adds space below the text. A multiple below 1
    ///   removes space above it first, then below it.
    /// - A minimum height adds space above the text.
    /// - An exact height has its baseline at 80% of the height.
    ///
    /// Negative and non-finite spacing values count as zero.
    #[must_use]
    pub fn spaced(self, spacing: LineSpacing) -> Self {
        let above = nonnegative(self.above);
        let below = nonnegative(self.below);
        match spacing {
            LineSpacing::Single => Self { above, below },
            LineSpacing::Multiple(lines) => {
                let lines = nonnegative(lines);
                if lines < 1.0 {
                    let height = self.height() * lines;
                    Self {
                        above: (height - below).max(0.0),
                        below: below.min(height),
                    }
                } else {
                    let extra = self.height() * (lines - 1.0);
                    Self {
                        above,
                        below: (below + extra).min(f64::MAX),
                    }
                }
            }
            LineSpacing::Exact(height) => {
                let height = nonnegative(height);
                let above = height * EXACT_ABOVE;
                Self {
                    above,
                    below: height - above,
                }
            }
            LineSpacing::AtLeast(height) => Self {
                above: above.max(nonnegative(height) - below),
                below,
            },
        }
    }
}

/// The value of `w:before` or `w:after`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Space {
    /// A length in points. Negative and non-finite values count as zero.
    Points(f64),
    /// `w:beforeAutospacing` or `w:afterAutospacing`.
    Auto,
}

impl Default for Space {
    fn default() -> Self {
        Self::Points(0.0)
    }
}

impl Space {
    fn points(self, compat: &Compat) -> f64 {
        match self {
            Self::Points(points) => nonnegative(points),
            Self::Auto if compat.no_html_spacing => FIXED_AUTO_SPACE,
            Self::Auto => AUTO_SPACE,
        }
    }
}

/// The settings of a paragraph that set the space around it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ParagraphSpacing {
    /// `w:before`.
    pub before: Space,
    /// `w:after`.
    pub after: Space,
    /// `w:contextualSpacing`: the paragraph has no space of its own next to a
    /// paragraph of the same style.
    pub contextual: bool,
    /// Two adjacent list items suppress automatic space unless
    /// [`Compat::no_html_spacing`] is set.
    pub list_item: bool,
}

/// What is above a paragraph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Above {
    /// The top of the first page of the document.
    DocumentStart,
    /// The top of a page that starts because the page before it is full or has
    /// a page break.
    PageTop,
    /// A paragraph on the same page.
    Paragraph {
        /// The spacing of that paragraph.
        spacing: ParagraphSpacing,
        /// The two paragraphs have the same `w:pStyle`.
        same_style: bool,
    },
}

impl ParagraphSpacing {
    /// The space in points between the paragraph and what is above it.
    pub fn space_above(&self, above: Above, compat: &Compat) -> f64 {
        match above {
            Above::DocumentStart => self.before.points(compat),
            Above::PageTop => 0.0,
            Above::Paragraph {
                spacing: previous,
                same_style,
            } => {
                let list = !compat.no_html_spacing && previous.list_item && self.list_item;
                let side = |own: &Self, space: Space| {
                    let removed = (own.contextual && same_style) || (list && space == Space::Auto);
                    if removed { 0.0 } else { space.points(compat) }
                };
                let after = side(&previous, previous.after);
                let before = side(self, self.before);
                if compat.no_html_spacing {
                    (after + before).min(f64::MAX)
                } else {
                    after.max(before)
                }
            }
        }
    }
}

/// Integer scaled points. One point contains 65,536 units.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct Sp(pub i64);

impl Sp {
    /// Convert a point length, rounding once at the input boundary.
    pub fn from_points(value: f64) -> Self {
        Self((value * 65536.).round() as i64)
    }

    /// The length in points.
    pub fn points(self) -> f64 {
        self.0 as f64 / 65536.
    }

    /// The nearest dot on a 600 DPI grid.
    pub fn dots(self) -> i64 {
        ratio(self.0, 25, 3 * 65536)
    }

    /// Convert a count of 600 DPI dots without accumulating dot rounding.
    pub fn from_dots(dots: i64) -> Self {
        Self(ratio(dots, 3 * 65536, 25))
    }
}

fn ratio(value: i64, numerator: i128, denominator: i128) -> i64 {
    let scaled = i128::from(value) * numerator;
    let n = (scaled + scaled.signum() * (denominator / 2)) / denominator;
    n.clamp(i64::MIN.into(), i64::MAX.into()) as i64
}

/// Grid for absolute positions. Keep unrounded advances between placements.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LayoutGrid {
    /// Retain scaled point precision.
    #[default]
    Unquantized,
    /// Use the nearest device dot, equal to 3/25 of a point.
    Word600Dpi,
}
impl LayoutGrid {
    /// Snap an absolute position to the selected grid.
    pub fn snap(self, value: Sp) -> Sp {
        match self {
            Self::Unquantized => value,
            Self::Word600Dpi => Sp::from_dots(value.dots()),
        }
    }
}
impl LineMetrics {
    /// Round individual font components directly from font units to the selected grid.
    pub fn line_box_on_grid(&self, size: Sp, compat: &Compat, grid: LayoutGrid) -> LineBox {
        if grid == LayoutGrid::Unquantized {
            return self.line_box(size.points(), compat);
        }
        let dots = |units: i32| {
            ratio(
                size.0.max(0),
                i128::from(units.max(0)) * 25,
                i128::from(self.units_per_em.get()) * 3 * 65536,
            )
        };
        let leading = if compat.no_leading {
            0
        } else {
            dots(self.leading)
        };
        LineBox {
            above: Sp::from_dots(dots(self.ascent).saturating_add(leading)).points(),
            below: Sp::from_dots(dots(self.descent)).points(),
        }
    }
}

/// A scaled point cursor with a remainder in thousandths of a scaled point.
/// This preserves twips and millipoints through half-dot ties.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VerticalPosition(i128);
impl VerticalPosition {
    /// Start at a scaled point coordinate.
    pub fn new(value: Sp) -> Self {
        Self(i128::from(value.0) * 1000)
    }
    /// Advance by a signed point distance, preserving the fractional remainder.
    pub fn advanced(self, points: f64) -> Self {
        let added = (points * 65536000.).round() as i128;
        Self(
            self.0
                .saturating_add(added)
                .clamp(i128::from(i64::MIN) * 1000, i128::from(i64::MAX) * 1000),
        )
    }
    /// Round once, at the output grid.
    pub fn position(self, grid: LayoutGrid) -> Sp {
        let units = match grid {
            LayoutGrid::Unquantized => 1000,
            LayoutGrid::Word600Dpi => 3 * 65536 * 40,
        };
        let n = ((self.0 + self.0.signum() * (units / 2)) / units) as i64;
        match grid {
            LayoutGrid::Unquantized => Sp(n),
            LayoutGrid::Word600Dpi => Sp::from_dots(n),
        }
    }
}
