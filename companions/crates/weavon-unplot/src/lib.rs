//! Recover Cartesian charts from PDF drawing commands.
//!
//! Use [unplot] with host geometry or [unplot_pdf] with a single PDF page.
//! Use [panels] to inspect a figure with several plots. An interval describes
//! the resolution of a drawn position. An error bar describes a separate mark
//! that the author drew.
//!
//! ```
//! use weavon_unplot::{Figure, RefusalReason, UnplotOutcome, unplot};
//! let image = Figure { raster: true, ..Figure::default() };
//! assert_eq!(unplot(&image), UnplotOutcome::Refused(RefusalReason::RasterOnly));
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod axes;
mod classify;
mod describe;
mod extract;
pub mod geometry;
mod legend;
pub mod pdf_input;
mod wire;

pub use axes::{Axis, Scale, Tick, Unit};
pub use classify::{RefusalReason, panels, unplot};
pub use describe::{AltRow, ChartDescription};
pub use geometry::{Color, Command, Figure, Path, Point, Rect, TextSpan};
pub use pdf_input::{parse_content, parse_pdf, parse_pdf_form, unplot_pdf};
pub use wire::{Source, WireError, to_number_graph_json};

/// Result of one extraction attempt.
#[derive(Debug, Clone, PartialEq)]
pub enum UnplotOutcome {
    /// A calibrated chart.
    Extracted(Box<ChartExtraction>),
    /// The drawing cannot support a unique result.
    Refused(RefusalReason),
}

/// Geometry of the data marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartKind {
    /// A single bar per position.
    Bar,
    /// Bars side by side at one position.
    GroupedBar,
    /// Adjacent components on the value axis.
    StackedBar,
    /// Connected samples.
    Line,
    /// Independent markers.
    Scatter,
}

/// Shape of a point symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Marker {
    /// Circular outline or disk.
    Circle,
    /// Square with horizontal sides.
    Square,
    /// Four corners on the two centre lines.
    Diamond,
    /// Three straight sides.
    Triangle,
    /// Two diagonal strokes.
    Cross,
    /// Horizontal and vertical strokes.
    Plus,
}

/// Values at the centre and both limits of the position interval.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Estimate {
    /// Central estimate.
    pub value: f64,
    /// Inclusive lower limit.
    pub low: f64,
    /// Inclusive upper limit.
    pub high: f64,
}
impl Estimate {
    /// Largest distance from the centre to a limit.
    pub fn uncertainty(self) -> f64 {
        (self.value - self.low).max(self.high - self.value)
    }
    pub(crate) fn valid(self) -> bool {
        self.low.is_finite()
            && self.high.is_finite()
            && self.low <= self.value
            && self.value <= self.high
    }
}

/// An axis coordinate. Category labels retain their spelling.
#[derive(Clone, Debug, PartialEq)]
pub enum Coordinate {
    /// Numeric coordinate, including dates in days since 1970-01-01.
    Number(Estimate),
    /// Exact tick label.
    Category(String),
}
impl Coordinate {
    /// Get a calibrated numeric coordinate.
    pub fn number(&self) -> Option<Estimate> {
        match self {
            Self::Number(n) => Some(*n),
            Self::Category(_) => None,
        }
    }
}

/// Distances from the sample to the lower and upper whisker ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ErrorBar {
    /// Magnitude below the sample.
    pub minus: f64,
    /// Magnitude above the sample.
    pub plus: f64,
    /// Calibrated lower endpoint.
    pub low: Estimate,
    /// Calibrated upper endpoint.
    pub high: Estimate,
}

/// One measured mark or line vertex.
#[derive(Clone, Debug, PartialEq)]
pub struct DataPoint {
    /// Horizontal coordinate or component width.
    pub x: Coordinate,
    /// Vertical coordinate or component height.
    pub y: Coordinate,
    /// Source centre, vertex, or outer end of a bar.
    pub position: Point,
    /// Source region in PDF points.
    pub bounds: Rect,
    /// Horizontal error, when drawn.
    pub x_error: Option<ErrorBar>,
    /// Vertical error, when drawn.
    pub y_error: Option<ErrorBar>,
    /// True at an intersection with the clip boundary.
    pub clipped: bool,
    /// Index in the list of stacks, if this point belongs to one.
    pub stack: Option<usize>,
}

/// Data marks with the same drawing style.
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    /// Legend text. An unlabelled series has no name.
    pub name: Option<String>,
    /// Device RGB key.
    pub color: [u8; 3],
    /// Stroke pattern.
    pub dash: Vec<f64>,
    /// Shape of independent marks.
    pub marker: Option<Marker>,
    /// Data in drawing order or category order.
    pub points: Vec<DataPoint>,
}

/// A stack measured independently at its outer boundary.
#[derive(Clone, Debug, PartialEq)]
pub struct Stack {
    /// Region that covers all components.
    pub bounds: Rect,
    /// Overall signed extent in data units.
    pub total: Estimate,
    /// Whisker at the outer edge, in the units of the total.
    pub error: Option<ErrorBar>,
    /// Printed total, if the drawing includes it.
    pub label: Option<String>,
}

/// A chart table and the calibration that produced it.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartExtraction {
    /// Chart structure.
    pub kind: ChartKind,
    /// True when the widths of bars encode the values.
    pub horizontal: bool,
    /// Detected plot area.
    pub frame: Rect,
    /// Axis along the bottom.
    pub x_axis: Axis,
    /// Axis along the left.
    pub y_axis: Axis,
    /// Series in order of first appearance.
    pub series: Vec<Series>,
    /// One total per signed stack.
    pub stacks: Vec<Stack>,
}
impl ChartExtraction {
    /// Map a horizontal position to a coordinate inside the frame.
    pub fn x_to_data(&self, x: f64) -> Option<Coordinate> {
        self.x_axis.to_data(x)
    }
    /// Map a vertical position to a coordinate inside the frame.
    pub fn y_to_data(&self, y: f64) -> Option<Coordinate> {
        self.y_axis.to_data(y)
    }
}
