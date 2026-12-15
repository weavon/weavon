//! Live, editable DrawingML charts in PPTX and XLSX files.
//!
//! A [`ChartSpec`] holds the kind, the titles, the categories and the
//! series of a chart. [`ChartSpec::parse_block`] reads one from the text of
//! a fenced `chart` block of `x_charts` or from a Vega-Lite specification
//! with inline data.
//!
//! A chart part by ECMA-376 Part 1 holds the data and the formulas that
//! name the cells of the data, so a spreadsheet or presentation program can
//! edit the chart and its data. In a workbook, the data table goes into
//! cells of the sheet, and the chart goes to the right of the data. On a
//! slide, the data table goes into an embedded workbook.

mod model;
mod parse;
mod value;

pub use model::{
    ChartError, ChartErrorKind, ChartFrame, ChartGrouping, ChartKind, ChartSeries, ChartSpec,
    LegendPosition,
};
