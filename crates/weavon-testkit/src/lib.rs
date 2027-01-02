//! Checks that the tests of the format crates share.
//!
//! Only dev dependencies name this crate. Each check stops the test with a panic when it fails.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

pub mod folder;
pub mod format_tests;
pub mod parity;
pub mod spans;
pub mod zip;
