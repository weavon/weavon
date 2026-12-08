mod blocks;
mod directives;
mod inlines;
mod lists;
mod tables;

use std::collections::{HashMap, HashSet};

use crate::CrateResult as Result;
use weavon_ast::{Meta, Pandoc};
use weavon_core::shared::{IdentifierSet, auto_identifier};
use weavon_core::{Context, Extension, ReaderOptions, Sources};

use crate::shared::STACK_LIMIT;

struct Parser<'a> {
    options: &'a ReaderOptions,
    context: &'a mut Context,
    meta: Meta,
    settings: HashMap<String, String>,
    macros: HashMap<String, String>,
    abbreviations: HashMap<String, String>,
    keywords: Vec<(String, bool)>,
    custom_keywords: bool,
    select: Vec<String>,
    exclude: Vec<String>,
    custom_exclude: bool,
    titles: Vec<String>,
    targets: HashSet<String>,
    notes: Vec<(String, Footnote)>,
    active_notes: Vec<String>,
    active_macros: Vec<String>,
    active_includes: Vec<String>,
    ids: IdentifierSet,
    empty_headings: usize,
    used_bytes: u64,
    expansion_limit: u64,
    includes_exhausted: bool,
    table_cells: usize,
    source: String,
    heading_shift: i64,
    select_active: bool,
    /// Whether the blocks being read are inside an item of a bullet or ordered
    /// list, at any depth.
    in_plain_item: bool,
}

#[derive(Clone)]
enum Footnote {
    Blocks(String),
    Inline(String),
}

impl Footnote {
    fn text(&self) -> &str {
        match self {
            Self::Blocks(text) | Self::Inline(text) => text,
        }
    }
}

pub(super) fn read(
    sources: &Sources,
    options: &ReaderOptions,
    context: &mut Context,
) -> Result<Pandoc> {
    let bytes = sources.0.iter().fold(0u64, |total, source| {
        total.saturating_add(source.text.len() as u64)
    });
    let expansion_limit = bytes
        .saturating_mul(32)
        .saturating_add(1 << 20)
        .min(context.limits.max_input_size);
    let mut parser = Parser {
        options,
        context,
        meta: Meta::default(),
        settings: HashMap::new(),
        macros: HashMap::new(),
        abbreviations: HashMap::new(),
        keywords: vec![("TODO".into(), false), ("DONE".into(), true)],
        custom_keywords: false,
        select: vec!["export".into()],
        exclude: vec!["noexport".into()],
        custom_exclude: false,
        titles: Vec::new(),
        targets: HashSet::new(),
        notes: Vec::new(),
        active_notes: Vec::new(),
        active_macros: Vec::new(),
        active_includes: Vec::new(),
        ids: IdentifierSet::new(),
        empty_headings: 0,
        used_bytes: 0,
        expansion_limit,
        includes_exhausted: false,
        table_cells: 0,
        source: String::new(),
        heading_shift: 0,
        select_active: false,
        in_plain_item: false,
    };
    parser.charge(bytes)?;
    // Collect document-wide definitions before reading any inline references.
    for source in &sources.0 {
        parser.source.replace_range(.., &source.name);
        parser.collect(&source.text.lines().collect::<Vec<_>>(), 0);
    }
    // The identifier of the title is taken before any heading gets one.
    if !parser.titles.is_empty() {
        let title = parser.titles.join("\n");
        let text = parser.inlines(&title, 1)?;
        let id = auto_identifier(&text, options.extensions);
        if !id.is_empty() {
            parser.ids.register(&id);
        }
    }
    parser.select_active = sources
        .0
        .iter()
        .any(|source| parser.has_select_tags(&source.text.lines().collect::<Vec<_>>()));
    let mut blocks = Vec::new();
    for source in &sources.0 {
        parser.source.replace_range(.., &source.name);
        blocks.extend(parser.blocks(&source.text.lines().collect::<Vec<_>>(), 0)?);
    }
    Ok(Pandoc {
        meta: parser.meta,
        blocks,
    })
}

impl Parser<'_> {
    fn remaining(&self) -> u64 {
        self.expansion_limit.saturating_sub(self.used_bytes)
    }

    fn charge(&mut self, bytes: u64) -> Result<()> {
        charge_bytes(&mut self.used_bytes, bytes, self.expansion_limit)
    }

    fn check_depth(&self, depth: usize) -> Result<()> {
        if depth >= self.context.limits.max_nesting_depth.min(STACK_LIMIT) {
            return Err(crate::BoxError::from(crate::parse_err(
                "Org content is nested too deeply.",
            )));
        }
        Ok(())
    }

    fn enabled(&self, extension: Extension) -> bool {
        self.options.extensions.contains(extension)
    }

    fn setting<'a>(&'a self, key: &str, default: &'a str) -> &'a str {
        self.settings.get(key).map_or(default, String::as_str)
    }
}

fn charge_bytes(used: &mut u64, bytes: u64, limit: u64) -> Result<()> {
    *used = used
        .checked_add(bytes)
        .filter(|&total| total <= limit)
        .ok_or_else(|| crate::parse_err("Org input exceeds the size limit."))?;
    Ok(())
}
