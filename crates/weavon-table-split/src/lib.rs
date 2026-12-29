#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
//! Rebuilds table grids from positioned PDF text.
//!
//! A PDF page has text with positions and drawn lines, and no table cells.
//! This crate finds the rows and the columns.
//!
//! - [`split_cell`] splits the text between two drawn lines into its columns
//!   and rows, and keeps a wrapped sentence in one cell.
//! - [`merge_fragments()`] joins the fragments of one table.
//! - [`extract_tables`] finds all tables of a page. It uses the two other
//!   functions, and it is the only function that most callers need.
//!
//! The crate has no dependencies, and it does not read files or the clock.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod bridge;
pub mod geometry;
pub mod grid;
pub mod inner_split;
pub mod merge_fragments;
mod rules;
mod section;
mod words;

pub use bridge::{Options, PageTables, extract_tables};
pub use geometry::{Axis, GridLine, Interval, SpanBox};
pub use grid::{Cell, Column, Piece, Row, TableGrid};
pub use inner_split::split_cell;
pub use merge_fragments::{FlowItem, MergeOptions, merge_fragments};
