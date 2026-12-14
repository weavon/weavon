//! The tests of the geometry, the codec, the summary and the arena.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a fixture error must stop the test"
)]

mod arena;
mod codec;
mod common;
mod geometry;
mod scene;
mod summary;
mod validate;
