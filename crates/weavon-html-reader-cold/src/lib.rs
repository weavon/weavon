//! Cold helpers for `weavon-html-reader`: Google Docs HTML normalization,
//! main-content (readability) extraction, RFC 3986 URI resolution, iframe
//! resource loading, table grid building, and smart-typography / TeX math /
//! raw-TeX text scanning.
//!
//! Compiled at `opt-level = "z"` so `weavon-html-reader` keeps its hot
//! tokenizer/parser path at `opt-level = "s"` without bloating the binary.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]

pub mod gdocs;
pub mod iframe;
pub mod post;
pub mod readability;
pub mod special;
#[doc(hidden)]
pub mod style_order;
pub mod table;
pub mod uri;
