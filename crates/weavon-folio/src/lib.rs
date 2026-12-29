//! Zero-dependency terminal animation and interactive reaction engine for Folio and Purl.
//!
//! Folio is the animated page character and Purl is the thread in front of it. This crate
//! implements the spring physics, block-character rasterizer, all 63 moves, session memory,
//! mouse interaction rules, one-line faces for sub-second commands, and terminal hygiene
//! primitives (colour downgrade, synchronized diffs, non-blocking OSC 11 theme probing, and
//! guaranteed mouse-mode teardown).

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![warn(missing_docs)]

include!("engine.rs");

pub mod command;
