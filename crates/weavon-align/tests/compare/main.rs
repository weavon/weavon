//! The tests of the document diff, the three-way merge, the clause matrix
//! and the citation check, through the public interface.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a fixture error must stop the test"
)]

mod citations;
mod common;
mod doc_diff;
mod matrix;
mod merge3;
