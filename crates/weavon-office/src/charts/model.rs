use std::fmt;
use std::num::NonZeroU32;

use weavon_archive::xml::first_invalid_xml_char;
use weavon_core::Limits;
use weavon_core::{Diagnostic, DiagnosticEntry};

use crate::texts;

/// The most series that one spreadsheet chart holds.
pub(crate) const MAX_SERIES: usize = 255;
pub(crate) const MAX_TEXT_CHARS: usize = 256;

/// The form of a chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ChartKind {
    /// Horizontal bars.
    Bar,
    /// Vertical bars.
    Column,
    /// Lines through the values of each series.
    Line,
    /// Filled areas below the values of each series.
    Area,
    /// One pie of the values of its one series.
    Pie,
    /// Points at x and y values.
    Scatter,
}

impl ChartKind {
    pub(crate) fn is_categorical(self) -> bool {
        self != ChartKind::Scatter
    }
}

/// Where the legend of a chart goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum LegendPosition {
    /// The chart has no legend.
    None,
    /// Right of the plot.
    #[default]
    Right,
    /// Below the plot.
    Bottom,
    /// Above the plot.
    Top,
    /// Left of the plot.
    Left,
}

/// How the series of a chart share the value axis.
///
/// `Clustered` and `Standard` both put each series on its own, and the
/// chart uses the term of its kind. A pie or a scatter chart cannot stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ChartGrouping {
    /// Each series on its own, side by side.
    #[default]
    Clustered,
    /// Each value on top of the values of the series before it.
    Stacked,
    /// Stacked, with each value shown as a share of its category total.
    PercentStacked,
    /// Each series on its own.
    Standard,
}

impl ChartGrouping {
    pub(crate) fn is_stacked(self) -> bool {
        matches!(self, ChartGrouping::Stacked | ChartGrouping::PercentStacked)
    }
}

/// One series of a chart.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ChartSeries {
    /// The name in the legend.
    pub name: String,
    /// The values. A chart with categories has one value for each category.
    pub values: Vec<f64>,
    /// The x values of a scatter chart, one for each value. Other kinds
    /// take `None`.
    pub x_values: Option<Vec<f64>>,
    /// The color as red, green and blue. A pie chart gives each slice its
    /// own color, so it does not use this color.
    pub color_rgb: Option<[u8; 3]>,
}

impl ChartSeries {
    /// Returns the series `name` with `values`, no x values and no color.
    pub fn new(name: impl Into<String>, values: Vec<f64>) -> Self {
        ChartSeries {
            name: name.into(),
            values,
            x_values: None,
            color_rgb: None,
        }
    }
}

/// The content of a chart.
///
/// A chart of each kind other than [`ChartKind::Scatter`] has categories,
/// and each series has one value for each category. A scatter chart has no
/// categories, and each series has x values.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ChartSpec {
    /// The form of the chart.
    pub kind: ChartKind,
    /// The title above the chart.
    pub title: Option<String>,
    /// The title of the category axis, or of the x axis of a scatter chart.
    pub x_title: Option<String>,
    /// The title of the value axis.
    pub y_title: Option<String>,
    /// The category labels.
    pub categories: Vec<String>,
    /// The series.
    pub series: Vec<ChartSeries>,
    /// The legend position.
    pub legend: LegendPosition,
    /// How the series share the value axis.
    pub grouping: ChartGrouping,
}

impl ChartSpec {
    /// Returns a chart of `kind` with no data, no titles, the legend on the
    /// right and the default grouping.
    pub fn new(kind: ChartKind) -> Self {
        ChartSpec {
            kind,
            title: None,
            x_title: None,
            y_title: None,
            categories: Vec::new(),
            series: Vec::new(),
            legend: LegendPosition::default(),
            grouping: ChartGrouping::default(),
        }
    }

    /// Checks that a spreadsheet chart can show the content.
    ///
    /// # Errors
    ///
    /// Returns `E_INVALID_VALUE` for data that does not match the kind, such
    /// as a pie chart with more than one series, a value that is not finite,
    /// or a character that XML does not allow.
    /// Returns `E_LIMIT` for more series than a spreadsheet chart holds, a
    /// text longer than the label limit, or a data table with more cells
    /// than `limits.max_table_cells`.
    #[cold]
    #[inline(never)]
    pub fn validate(&self, limits: &Limits) -> Result<(), ChartError> {
        if self.series.is_empty() {
            return Err(chart_err!(InvalidValue, "The chart has no series"));
        }
        if self.series.len() > MAX_SERIES {
            return Err(chart_err!(
                Limit,
                "The chart has {} series, more than the limit of {}",
                self.series.len(),
                MAX_SERIES
            ));
        }
        for (what, text) in [
            ("title", &self.title),
            ("x axis title", &self.x_title),
            ("y axis title", &self.y_title),
        ] {
            if let Some(text) = text {
                check_text(&weavon_ast::join_text!("The ", what), text)?;
            }
        }
        for (at, category) in self.categories.iter().enumerate() {
            check_text(&weavon_ast::join_text!("The category ", at + 1), category)?;
        }
        let stacks = self.grouping.is_stacked();
        if stacks && matches!(self.kind, ChartKind::Pie | ChartKind::Scatter) {
            return Err(chart_err!(
                InvalidValue,
                "A {} chart cannot stack its series",
                kind_name(self.kind)
            ));
        }
        if self.kind == ChartKind::Pie && self.series.len() > 1 {
            return Err(chart_err!(
                InvalidValue,
                "A pie chart takes one series, not {}",
                self.series.len()
            ));
        }
        if self.kind.is_categorical() && self.categories.is_empty() {
            return Err(chart_err!(InvalidValue, "The chart has no categories"));
        }
        if !self.kind.is_categorical() && !self.categories.is_empty() {
            return Err(chart_err!(
                InvalidValue,
                "A scatter chart takes no categories"
            ));
        }
        for series in &self.series {
            self.check_series(series)?;
        }
        let (rows, cols) = self.table_size();
        if rows.saturating_mul(cols) > limits.max_table_cells {
            return Err(chart_err!(
                Limit,
                "The data table has {} rows of {} cells, more than the limit of {} cells",
                rows,
                cols,
                limits.max_table_cells
            ));
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn check_series(&self, series: &ChartSeries) -> Result<(), ChartError> {
        let name = &series.name;
        check_text("A series name", name)?;
        if series.values.is_empty() {
            return Err(chart_err!(
                InvalidValue,
                "The series {} has no values",
                name
            ));
        }
        if self.kind.is_categorical() {
            if series.x_values.is_some() {
                return Err(chart_err!(
                    InvalidValue,
                    "The series {} has x values, which only a scatter chart takes",
                    name
                ));
            }
            if series.values.len() != self.categories.len() {
                return Err(chart_err!(
                    InvalidValue,
                    "The series {} has {} values, but the chart has {} categories",
                    name,
                    series.values.len(),
                    self.categories.len()
                ));
            }
        } else {
            let Some(xs) = &series.x_values else {
                return Err(chart_err!(
                    InvalidValue,
                    "The scatter series {} has no x values",
                    name
                ));
            };
            if xs.len() != series.values.len() {
                return Err(chart_err!(
                    InvalidValue,
                    "The scatter series {} has {} x values and {} y values",
                    name,
                    xs.len(),
                    series.values.len()
                ));
            }
            check_finite(name, "x value", xs)?;
        }
        check_finite(name, "value", &series.values)?;
        if self.kind == ChartKind::Pie
            && let Some(at) = series.values.iter().position(|value| *value < 0.0)
        {
            return Err(chart_err!(
                InvalidValue,
                "The pie series {} has a negative value at point {}",
                name,
                at + 1
            ));
        }
        Ok(())
    }

    pub(crate) fn table_size(&self) -> (usize, usize) {
        if self.kind.is_categorical() {
            (self.categories.len() + 1, self.series.len() + 1)
        } else {
            let longest = self
                .series
                .iter()
                .map(|series| series.values.len())
                .max()
                .unwrap_or(0);
            (longest + 1, self.series.len() * 2)
        }
    }
}

fn kind_name(kind: ChartKind) -> &'static str {
    match kind {
        ChartKind::Bar => "bar",
        ChartKind::Column => "column",
        ChartKind::Line => "line",
        ChartKind::Area => "area",
        ChartKind::Pie => "pie",
        ChartKind::Scatter => "scatter",
    }
}

#[cold]
#[inline(never)]
fn check_text(what: &str, text: &str) -> Result<(), ChartError> {
    if let Some((_, ch)) = first_invalid_xml_char(text) {
        return Err(chart_err!(
            InvalidValue,
            "{} has the character U+{}, which XML does not allow",
            what,
            format_args!("{:04X}", u32::from(ch))
        ));
    }
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(chart_err!(
            Limit,
            "{} has more than {} characters",
            what,
            MAX_TEXT_CHARS
        ));
    }
    Ok(())
}

fn check_finite(name: &str, what: &str, values: &[f64]) -> Result<(), ChartError> {
    match values.iter().position(|value| !value.is_finite()) {
        Some(at) => Err(chart_err!(
            InvalidValue,
            "The series {} has the {} {} at point {}, which is not a finite number",
            name,
            what,
            values.get(at).copied().unwrap_or(f64::NAN),
            at + 1
        )),
        None => Ok(()),
    }
}

/// The position and the size of a chart on a slide, in EMU (English Metric
/// Units, with `914400` in one inch).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ChartFrame {
    /// The distance from the left edge of the slide.
    pub x: u32,
    /// The distance from the top edge of the slide.
    pub y: u32,
    /// The width.
    pub width: NonZeroU32,
    /// The height.
    pub height: NonZeroU32,
}

impl ChartFrame {
    /// Returns the frame at `x`, `y` with `width` and `height`.
    pub fn new(x: u32, y: u32, width: NonZeroU32, height: NonZeroU32) -> Self {
        ChartFrame {
            x,
            y,
            width,
            height,
        }
    }
}

/// The kind of a [`ChartError`]. Each kind has one stable code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ChartErrorKind {
    /// The text is not a chart block, a Vega-Lite specification, YAML or
    /// JSON.
    Parse,
    /// A value cannot go into the chart.
    InvalidValue,
    /// The input or the data is larger than a limit.
    Limit,
}

impl ChartErrorKind {
    /// Returns the stable code of the kind, by `docs/adr/0011-errors.md`.
    pub fn code(self) -> &'static str {
        match self {
            ChartErrorKind::Parse => "E_PARSE",
            ChartErrorKind::InvalidValue => "E_INVALID_VALUE",
            ChartErrorKind::Limit => "E_LIMIT",
        }
    }
}

/// Why a chart specification cannot make a chart.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChartError(Box<ErrorParts>);

#[derive(Debug, Clone, PartialEq, Eq)]
struct ErrorParts {
    kind: ChartErrorKind,
    message: String,
}

impl ChartError {
    #[cold]
    #[inline(never)]
    pub(crate) fn said(kind: ChartErrorKind, id: u16, values: &[&dyn fmt::Display]) -> Self {
        ChartError(Box::new(ErrorParts {
            kind,
            message: texts::said(id, values),
        }))
    }

    /// Returns the kind.
    pub fn kind(&self) -> ChartErrorKind {
        self.0.kind
    }

    /// Returns the stable code of the kind.
    pub fn code(&self) -> &'static str {
        self.0.kind.code()
    }

    /// Returns the text for a person.
    pub fn message(&self) -> &str {
        &self.0.message
    }

    /// Returns the diagnostic of the error.
    pub fn to_diagnostic_entry(&self) -> DiagnosticEntry {
        DiagnosticEntry::from(Diagnostic::error(self.code(), &self.0.message))
    }
}

impl fmt::Display for ChartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.message)
    }
}

impl std::error::Error for ChartError {}
