//! The WebAssembly module of Weavon (ADR 32).
//!
//! Build the module for `wasm32-unknown-unknown`:
//!
//! ```text
//! cargo build -p weavon-wasm --target wasm32-unknown-unknown --profile dist
//! ```
//!
//! The ES module `js/weavon.mjs` loads the `.wasm` file in a browser or in
//! Node.js and needs no npm package.
//!
//! - [`api`] has the operations in safe Rust: `version`, `formats`,
//!   `sniff_format`, `convert`, `diff`, `chunk`, `lint`, `inspect`,
//!   `extract`, `check` and `edit`. Each one runs in a sandbox with no files,
//!   no network and no environment.
//! - [`session`] has the callbacks, the limits and the cancel token that a
//!   host gives to an operation. The Node.js addon and the Python extension
//!   run the same operations with their own sessions.
//! - [`abi`] has the exported functions that read and write linear memory.
//!   Only this module has `unsafe` code.
//!
//! # Cargo features
//!
//! | Feature | Formats |
//! | --- | --- |
//! | `core-bundle` (default) | Markdown and HTML |
//! | `pdf` | PDF output with the embedded engine |
//! | `latex` | LaTeX reader and writer |
//! | `editor` | Addressed DOCX, PPTX and XLSX edits |
//! | `office` | DOCX, ODT, PPTX, XLSX, RTF, CSV and TSV |
//! | `epub` | EPUB |
//! | `academic` | BibTeX, Typst, Org, reStructuredText and citations |
//! | `all-formats` | Each format family and `pdf` |
//! | `lua` | Lua filters. `wasm32-unknown-unknown` has no C library for Lua, so only the native packages turn it on. |
//!
//! The gzipped core bundle must stay below 4 MB.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub mod abi;
pub mod api;
mod base64;
pub mod session;
