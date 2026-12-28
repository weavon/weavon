//! Tests of `weavon-trust` with whole PDF files.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test file that is not as expected stops the test"
)]

mod common;
mod limits;
mod overlays;
mod shadow_attacks;
mod signatures;
mod structure;
mod values;
