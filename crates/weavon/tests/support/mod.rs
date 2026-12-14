//! Shared helpers for the diagram integration tests.
#![allow(
    dead_code,
    unreachable_pub,
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used,
    reason = "shared test support: each integration test uses a subset, and the module runs only under cargo test"
)]

pub mod corpus;
pub mod metrics;
