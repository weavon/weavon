//! The tests of the reader, the filters, the page tree and the writer.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a fixture error must stop the test"
)]

mod filters;
mod fixture;
mod lexer;
mod pages;
mod random_access;
mod real;
mod safety;
mod writer;
mod xref;
