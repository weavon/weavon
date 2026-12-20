//! The tests of reading order, headings, tables, lists, code, equations, figures,
//! running text, cancellation and streaming, on synthetic pages.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a fixture error must stop the test"
)]

mod columns;
mod common;
mod content;
mod equations;
mod headings;
mod lists;
mod records;
mod streaming;
mod sums;
mod tables;
mod writing;
