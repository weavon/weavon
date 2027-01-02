//! Hot Pandoc AST types, traversal, Unicode categories, and fast JSON codec
//! compiled at `opt-level = "s"` for `weavon-ast`.
//!
//! The document types are part of the stable Rust API. Weavon reserves
//! `case_fold`, `keyword`, `pairs`, `slicing` and `_anchor_shared_generics`
//! for use between its crates. They can change in a patch release.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]

#[doc(hidden)]
pub mod case_fold;
mod col_specs;
pub mod json;
#[doc(hidden)]
pub mod keyword;
pub mod ordered_map;
#[doc(hidden)]
pub mod pairs;
mod parts;
#[doc(hidden)]
pub mod slicing;
mod types;
pub mod ucd;

pub use col_specs::ColSpecs;
pub use ordered_map::OrderedMap;
pub use parts::{Part, PartMut};
pub use types::*;

/// Anchors shared `std` / `hashbrown` / `compact_str` / AST monomorphizations
/// in this `opt-level = "s"` crate so downstream `opt-level = "z"` crates
/// (`weavon-ast`, `weavon-core`, `weavon-templates`, `weavon-yaml`, etc.) reuse
/// non-`minsize` copies via `share-generics` instead of exporting `minsize`
/// copies to hot crates. Dead-stripped from the final binary by fat LTO.
#[doc(hidden)]
#[inline(never)]
pub fn _anchor_shared_generics(s: &str, needle: &str, ch: char) -> usize {
    use slicing::SliceExt as _;
    use std::collections::HashMap;
    let mut map: HashMap<Text, usize> = HashMap::new();
    let mut str_map: HashMap<&str, usize> = HashMap::new();
    let t = Text::new(s);
    let r: &str = t.as_ref();
    let mut acc = usize::from(r.is_empty());
    map.insert(t.clone(), acc);
    str_map.insert(s, acc);
    if let Some(&v) = map.get(r) {
        acc = acc.wrapping_add(v);
    }
    if let Some(&v) = str_map.get(needle) {
        acc = acc.wrapping_add(v);
    }
    for (k, v) in &map {
        acc = acc.wrapping_add(k.len()).wrapping_add(*v);
    }
    if let Some(i) = s.find(needle) {
        acc = acc.wrapping_add(i);
    }
    if let Some(i) = s.find(ch) {
        acc = acc.wrapping_add(i);
    }
    if let Some(i) = s.rfind(ch) {
        acc = acc.wrapping_add(i);
    }
    if s.starts_with(needle)
        || s.starts_with(ch)
        || s.starts_with(char::is_whitespace)
        || s.starts_with([' ', '\t'])
        || s.ends_with(char::is_whitespace)
        || s.ends_with(ch)
    {
        acc = acc.wrapping_add(1);
    }
    let trimmed = s
        .strip_prefix(needle)
        .unwrap_or(s)
        .strip_suffix(ch)
        .unwrap_or(s)
        .trim_start_matches(char::is_whitespace)
        .trim_start_matches(ch)
        .trim_start_matches([' ', '\t', '\n', '\r'])
        .trim_end_matches(char::is_whitespace)
        .trim_end_matches(ch);
    acc = acc
        .wrapping_add(trimmed.len())
        .wrapping_add(s.at(acc..).len())
        .wrapping_add(s.at(..acc).len())
        .wrapping_add(s.at(acc..s.len()).len());
    for part in s.split(ch) {
        acc = acc.wrapping_add(part.len());
    }
    for part in s.rsplit(ch) {
        acc = acc.wrapping_add(part.len());
    }
    for w in s.split_whitespace() {
        acc = acc.wrapping_add(w.len());
    }
    let mut blocks: Vec<Block> = vec![Block::HorizontalRule];
    blocks.extend(vec![Block::Div(Box::new((
        Attr::new(s, Vec::new(), Vec::new()),
        Vec::new(),
    )))]);
    let mut inlines: Vec<Inline> = vec![Inline::Space];
    inlines.extend(vec![Inline::Str(t.clone())]);
    let mut strings: Vec<String> = Vec::new();
    let owned = format!("{t}:{acc}");
    let t2 = Text::from(owned.clone());
    strings.push(owned);
    strings.reserve(4);
    let mut slices: Vec<&str> = Vec::new();
    slices.push(s);
    slices.reserve(4);
    if slices.contains(&needle) {
        acc = acc.wrapping_add(slices.join(needle).len());
    }
    let mut chars: Vec<char> = Vec::new();
    chars.push(ch);
    chars.reserve(4);
    let mut nums: Vec<usize> = vec![acc; 2];
    nums.resize(3, 0);
    let repeated = b" ".repeat(2);
    acc = acc
        .wrapping_add(t2.len())
        .wrapping_add(blocks.len())
        .wrapping_add(inlines.len())
        .wrapping_add(strings.len())
        .wrapping_add(chars.len())
        .wrapping_add(nums.len())
        .wrapping_add(repeated.len());
    acc
}
