mod blocks;
mod directives;
mod inlines;
mod lists;
mod tables;

use crate::gather::one;
use std::collections::HashMap;

use crate::CrateResult as Result;
use weavon_ast::{Meta, Pandoc};
use weavon_core::shared::{IdentifierSet, auto_identifier};
use weavon_core::{Context, Extension, ReaderOptions, Sources};

use crate::shared::STACK_LIMIT;

struct Parser<'a> {
    options: &'a ReaderOptions,
    context: &'a mut Context,
    meta: Meta,
    /// The lines of the property drawer at the start of the document.
    properties: Vec<(String, String)>,
    settings: HashMap<String, String>,
    macros: HashMap<String, String>,
    abbreviations: HashMap<String, String>,
    keywords: Vec<(String, bool)>,
    custom_keywords: bool,
    select: Vec<String>,
    exclude: Vec<String>,
    custom_exclude: bool,
    titles: Vec<String>,
    targets: HashMap<String, String>,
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
    /// The source column of the first column of the list item lines being read.
    item_offset: usize,
    /// The source column of the marker of the list item being read, and the
    /// lowest source column at which a `#+begin_` block after its nested list
    /// still belongs to that list.
    item_parent: Option<(usize, usize)>,
    /// The source column of each line that a list item took from a column at
    /// or before its marker, by the address of its first character after the
    /// indentation.
    moved_columns: HashMap<usize, usize>,
    /// Whether the blocks being read are inside an item of a bullet or ordered
    /// list, at any depth.
    in_plain_item: bool,
    blank_or_end_after: bool,
    unterminated_end_address: Option<usize>,
}

#[derive(Clone)]
enum Footnote {
    Blocks {
        body: String,
        blank_or_end_after: bool,
    },
    Inline(String),
}

impl Footnote {
    fn text(&self) -> &str {
        match self {
            Self::Blocks { body, .. } | Self::Inline(body) => body,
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
        properties: Vec::new(),
        settings: HashMap::new(),
        macros: HashMap::new(),
        abbreviations: HashMap::new(),
        keywords: vec![("TODO".into(), false), ("DONE".into(), true)],
        custom_keywords: false,
        select: one("export".into()),
        exclude: one("noexport".into()),
        custom_exclude: false,
        titles: Vec::new(),
        targets: HashMap::new(),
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
        item_offset: 0,
        item_parent: None,
        moved_columns: HashMap::new(),
        in_plain_item: false,
        blank_or_end_after: true,
        unterminated_end_address: None,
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
    // The properties come after the keywords, the last one first, so the first
    // property of a name gives the value.
    for (key, value) in parser.properties.into_iter().rev() {
        parser.meta.insert(
            key,
            weavon_ast::MetaValue::MetaString(weavon_core::shared::text_owned(value)),
        );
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
