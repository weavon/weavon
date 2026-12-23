//! The tests of the geometry, the codec, the summaries, the arena, the page diff and the
//! SVG previews.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a fixture error must stop the test"
)]

mod arena;
mod codec;
mod common;
mod document_summary;
mod geometry;
mod overlay;
mod page_diff;
mod pixels;
mod scene;
mod summary;
mod validate;
mod xml;
