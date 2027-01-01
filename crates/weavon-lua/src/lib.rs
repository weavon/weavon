//! Lua 5.4 for Weavon: the Lua state, the Pandoc document types in Lua, and
//! Lua filters.
//!
//! The crate builds Lua 5.4.8 from the unchanged sources of lua.org with the
//! compile-time configuration of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> (ADR 11 in `docs/ADR.md`).
//!
//! ```
//! use weavon_ast::{Block, Inline, Pandoc};
//! use weavon_core::Context;
//! use weavon_lua::{FilterEnvironment, JsonFilter, LuaFilter, References, apply_filter};
//!
//! let mut doc = Pandoc {
//!     meta: Default::default(),
//!     blocks: vec![Block::Para(vec![Inline::Str("word".into())])],
//! };
//! let filter = LuaFilter {
//!     path: "upper.lua",
//!     source: b"function Str(el) return pandoc.Str(el.text:upper()) end",
//! };
//! let mut context = Context::pure();
//! apply_filter(&mut doc, &filter, &FilterEnvironment::new("html"), &mut context).unwrap();
//! assert_eq!(
//!     doc.blocks,
//!     vec![Block::Para(vec![Inline::Str("WORD".into())])]
//! );
//! ```
//!
//! The crate is empty in a WebAssembly build.
#![cfg(not(target_arch = "wasm32"))]

#[macro_use(cold, say)]
extern crate weavon_data;

mod bridge;
mod c_os;
mod chunks;
mod cold_text;
mod construct;
mod convert;
mod encodings;
mod filter;
mod formats;
mod guard;
mod host;
mod image;
mod json;
mod layout;
mod log;
mod lpeg;
mod mediabag;
mod module;
mod normalize;
mod object;
mod options;
mod os;
mod path;
mod peek;
mod pool;
mod properties;
mod push;
mod references;
mod repl;
mod run_filter;
mod runtime;
mod sandbox;
mod scaffolding;
mod script;
mod show;
mod simple_table;
mod source;
#[cfg(test)]
mod sources;
mod state;
mod steps;
mod structure;
mod system;
mod template;
#[cfg(test)]
mod tests;
mod text;
mod tree;
mod typed;
mod utils;
mod vfs;
mod walk;
mod xdg;
mod zip;

pub use convert::{ReaderLookup, WriterLookup};
pub use filter::{
    FilterEnvironment, JsonFilter, LuaFilter, References, apply_filter, apply_filter_files,
};
pub use guard::{LoadCheck, LoadDecision, LoadKind, LoaderGuard};
pub use peek::{AST_BYTE_LIMIT_MESSAGE, AST_NODE_LIMIT_MESSAGE};
pub use pool::{PoolStats, ThreadPoolGuard, enable_thread_pool, pool_stats, reset_pool_stats};
pub use runtime::{
    CANCELLED_MESSAGE, DEADLINE_MESSAGE, FINALIZER_MESSAGE, INSTRUCTION_LIMIT_MESSAGE, LuaRuntime,
    Mode, PATTERN_LIMIT_MESSAGE, RuntimeLimits,
};
pub use script::{
    CustomScript, InterpreterAction, InterpreterRequest, Invocation, ScriptKind,
    parse_interpreter_args, read_script, run_interpreter, run_script,
};
