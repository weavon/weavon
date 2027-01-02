//! The code that drops the AST, for the program to contain once.
//!
//! An optimized crate compiles its own copy of the drop code of each type that
//! it drops. `tools/measure/dist_build.py` compiles this crate so that it
//! exports its copies, and the crates above it link to them.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::ptr::drop_in_place;

use weavon_ast_core::{Attr, Block, Inline, MetaValue, Pandoc};

static _DOCUMENT: unsafe fn(*mut Pandoc) = drop_in_place;
static _BLOCK: unsafe fn(*mut Block) = drop_in_place;
static _INLINE: unsafe fn(*mut Inline) = drop_in_place;
static _META_VALUE: unsafe fn(*mut Option<MetaValue>) = drop_in_place;
static _CONTAINER: unsafe fn(*mut Box<(Attr, Vec<Block>)>) = drop_in_place;
static _SPAN: unsafe fn(*mut Box<(Attr, Vec<Inline>)>) = drop_in_place;
