//! Expands the include directives of a document, one file at a time.

use std::sync::Arc;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Block, Meta};
use weavon_core::{
    CompatMode, Context, Error, FormatId, ReaderOptions, Source, Sources, default_extensions,
};

use crate::WeavonResult as Result;
use crate::formats;
use crate::util::{child_block_lists_mut, is_absolute_path, join_path, parent_dir};

use super::data::{self, DataFormat, JsonOutcome};
use super::spans::FileSpans;
use super::{
    Directive, IncludeOptions, Key, MAX_INCLUDE_BYTES, bad_directive, decode_file, fail,
    format_for_path, is_within, select_text, shift_headings,
};

type Content = (Vec<Block>, Meta, Option<Arc<FileSpans>>);

pub(super) struct State<'a> {
    options: &'a IncludeOptions,
    reader_options: ReaderOptions,
    /// The working folder of the host, for relative paths.
    working_dir: Option<String>,
    /// The absolute root folder.
    root: String,
    /// The root folder with its links resolved, when the host has real files.
    pub(super) canonical_root: Option<String>,
    max_total_bytes: usize,
    /// The number of expansions so far.
    expansions: usize,
    /// The size of the included text so far, in bytes.
    total_bytes: usize,
    /// The largest stack length so far.
    deepest: usize,
    /// The path of each expansion, in order, with repeats.
    visits: Vec<String>,
    cache: Vec<(Directive, Expanded)>,
    /// The chain of open files, the root first.
    stack: Vec<String>,
    pub(super) included: Vec<String>,
}

/// The content of one expansion, with its nested expansions, and the cost
/// of the expansion.
#[derive(Debug, Clone)]
struct Expanded {
    blocks: Vec<Block>,
    meta: Meta,
    spans: Option<Arc<FileSpans>>,
    /// The number of expansions, the first one included.
    expansions: usize,
    /// The size of the included text, in bytes.
    bytes: usize,
    /// The paths of the expansions, the first one included.
    visits: Vec<String>,
    /// The nesting depth, 1 for a file without includes.
    depth: usize,
}

impl<'a> State<'a> {
    pub(super) fn new(
        options: &'a IncludeOptions,
        reader_options: ReaderOptions,
        working_dir: Option<String>,
        root: String,
        canonical_root: Option<String>,
        max_total_bytes: usize,
    ) -> Self {
        State {
            options,
            reader_options,
            working_dir,
            root,
            canonical_root,
            max_total_bytes,
            expansions: 0,
            total_bytes: 0,
            deepest: 0,
            visits: Vec::new(),
            cache: Vec::new(),
            stack: options
                .source_file
                .iter()
                .map(|file| join_path("", file))
                .collect(),
            included: Vec::new(),
        }
    }
}

impl State<'_> {
    /// Expands the directives of a list of blocks, and the directives in
    /// each nested list.
    pub(super) fn expand_document(
        &mut self,
        blocks: &mut Vec<Block>,
        dir: &str,
        meta: &mut Meta,
        context: &mut Context,
    ) -> Result<Option<FileSpans>> {
        let mut file = (context.track_source_spans() && !context.source_map().is_empty())
            .then(|| FileSpans::record(blocks, context.span_table()));
        self.expand_list(blocks, dir, meta, context, &mut file)?;
        Ok(file)
    }

    fn expand_list(
        &mut self,
        blocks: &mut Vec<Block>,
        dir: &str,
        meta: &mut Meta,
        context: &mut Context,
        file: &mut Option<FileSpans>,
    ) -> Result<()> {
        let mut index = 0;
        while index < blocks.len() {
            if let Some(directive) = Directive::from_block(blocks.at(index)) {
                let (replacement, spans) = self.include(&directive, dir, meta, context)?;
                if let Some(file) = file {
                    file.children.push(
                        spans.unwrap_or_else(|| Arc::new(FileSpans::generated(&replacement))),
                    );
                }
                let count = replacement.len();
                blocks.splice(index..=index, replacement);
                index += count;
                continue;
            }
            for list in child_block_lists_mut(blocks.at_mut(index)) {
                self.expand_list(list, dir, meta, context, file)?;
            }
            index += 1;
        }
        Ok(())
    }

    /// Reads, selects and parses one included file, or takes it from the
    /// cache.
    fn include(
        &mut self,
        directive: &Directive,
        dir: &str,
        meta: &mut Meta,
        context: &mut Context,
    ) -> Result<(Vec<Block>, Option<Arc<FileSpans>>)> {
        context.check_deadline()?;
        if directive.file.is_empty() {
            return Err(fail(
                context,
                "E_INCLUDE_DIRECTIVE",
                "an include directive has no file".to_owned(),
                "add a file path, for example `!include chapter.md`",
            ));
        }
        let path = join_path(dir, &directive.file);
        if !self.options.allow_outside_root {
            self.check_root(&directive.file, &path, context)?;
        }
        if self.stack.contains(&path) {
            let mut chain = self.stack.clone();
            chain.push(path);
            let chain = chain.join(" -> ");
            return Err(fail(
                context,
                "E_INCLUDE_CYCLE",
                weavon_ast::join_text!("include cycle: ", chain),
                "remove one include directive of the chain",
            ));
        }
        self.check_depth(1, &path, context)?;
        let mut key = directive.clone();
        key.file.clone_from(&path);
        key.values[Key::ShiftHeadings as usize] = None;
        let expanded = match self.cache.iter().find(|(k, _)| k == &key) {
            Some((_, hit)) => {
                let hit = hit.clone();
                self.check_depth(hit.depth, &path, context)?;
                self.spend(hit.expansions, hit.bytes, &path, context)?;
                self.deepest = self.deepest.max(self.stack.len() + hit.depth);
                for visit in &hit.visits {
                    if !self.included.contains(visit) {
                        self.included.push(visit.clone());
                    }
                }
                self.visits.extend(hit.visits.iter().cloned());
                hit
            }
            None => {
                let expanded = self.expand_file(directive, path.clone(), context)?;
                self.cache.push((key, expanded.clone()));
                expanded
            }
        };
        let mut blocks = expanded.blocks;
        if let Some(shift) = directive.get(Key::ShiftHeadings) {
            let shift: i64 = shift.trim().parse().map_err(|_| {
                bad_directive(
                    context,
                    &path,
                    &weavon_ast::join_text!("`shift-headings` is not a number: ", shift),
                    "use a whole number, for example `shift-headings=1`",
                )
            })?;
            shift_headings(&mut blocks, shift);
        }
        for (key, value) in expanded.meta.0 {
            meta.0.entry(key).or_insert(value);
        }
        Ok((blocks, expanded.spans))
    }

    /// Reads, selects and parses one file, and expands its own directives.
    fn expand_file(
        &mut self,
        directive: &Directive,
        path: String,
        context: &mut Context,
    ) -> Result<Expanded> {
        let (expansions, bytes, visits) = (self.expansions, self.total_bytes, self.visits.len());
        let stack_len = self.stack.len();
        self.spend(1, 0, &path, context)?;
        self.visits.push(path.clone());
        let limit = usize::try_from(context.limits.max_input_size.min(MAX_INCLUDE_BYTES))
            .unwrap_or(usize::MAX);
        let bytes_read = match context.host().read_file_limited(&path, limit) {
            Ok(bytes) => bytes,
            Err(error) => {
                return Err(fail(
                    context,
                    "E_INCLUDE_READ",
                    weavon_ast::join_text!("cannot read the included file ", path, ": ", error),
                    "check the path; a relative path starts at the folder of the including file",
                ));
            }
        };
        if !self.included.contains(&path) {
            self.included.push(path.clone());
        }
        self.deepest = self.deepest.max(stack_len + 1);
        let table = match directive.get(Key::Code) {
            Some(_) => None,
            None => DataFormat::detect(&path, directive.get(Key::Format)),
        };
        let (blocks, meta, spans) = if table == Some(DataFormat::Xlsx) {
            self.spend(0, bytes_read.len(), &path, context)?;
            let blocks = data::parse_xlsx(&bytes_read, directive, &path, context)?;
            (blocks, Meta::default(), None)
        } else {
            self.expand_text(directive, table, bytes_read, &path, context)?
        };
        Ok(Expanded {
            blocks,
            meta,
            spans,
            expansions: self.expansions - expansions,
            bytes: self.total_bytes - bytes,
            visits: self.visits.get(visits..).unwrap_or_default().to_vec(),
            depth: self.deepest.saturating_sub(stack_len).max(1),
        })
    }

    fn expand_text(
        &mut self,
        directive: &Directive,
        table: Option<DataFormat>,
        bytes: Vec<u8>,
        path: &str,
        context: &mut Context,
    ) -> Result<Content> {
        let mut text = decode_file(bytes, path, context)?;
        let mut skipped = 0;
        let json = table == Some(DataFormat::Json);
        if table.is_some() && !json {
            data::check_delimited(&text, path, context)?;
        }
        let json_table =
            json && (directive.get(Key::Format).is_some() || directive.has_table_attrs());
        if table.is_none() || (directive.selects_text() && !json_table) {
            (text, skipped) = select_text(&text, directive).map_err(|message| {
                bad_directive(
                    context,
                    path,
                    &message,
                    "check the `lines`, `start` and `end` attributes",
                )
            })?;
        }
        self.spend(0, text.len(), path, context)?;
        if json {
            // A JSON table without `pointer` must be a top-level array `[...]`.
            // Objects (including deeply nested Pandoc AST JSON) and text-selected
            // non-arrays go straight to the regular Pandoc JSON reader so the
            // table depth/value cap never rejects valid Pandoc AST JSON.
            if (json_table || text.trim_start().starts_with('['))
                && let JsonOutcome::Blocks(blocks) =
                    data::parse_json(text.as_bytes(), directive, path, context)?
            {
                return Ok((blocks, Meta::default(), None));
            }
            return self.parse_text_document(text, skipped, "json", path, context);
        }
        if let Some(format) = table {
            let blocks = data::parse_delimited(&text, format, directive, path, context)?;
            return Ok((blocks, Meta::default(), None));
        }
        if let Some(language) = directive.get(Key::Code) {
            let classes = if language.is_empty() {
                Vec::new()
            } else {
                vec![weavon_core::shared::text_from(language)]
            };
            let code = weavon_core::shared::text_from(text.trim_end_matches('\n'));
            let block = Block::code_block(Attr::new("", classes, vec![]), code);
            return Ok((vec![block], Meta::default(), None));
        }
        let format = directive
            .get(Key::Format)
            .unwrap_or_else(|| format_for_path(path));
        self.parse_text_document(text, skipped, format, path, context)
    }

    fn parse_text_document(
        &mut self,
        selected: String,
        skipped: u32,
        format: &str,
        path: &str,
        context: &mut Context,
    ) -> Result<Content> {
        let reader = formats::text_reader_with_mode(format, CompatMode::Native)
            .ok_or_else(|| Error::UnknownReader(weavon_core::shared::text_from(format)))?;
        let mut options = self.reader_options.clone();
        if format != FormatId::Markdown {
            options.extensions = default_extensions(format);
        }
        let sources = Sources(vec![Source {
            name: weavon_core::shared::text_from(path),
            text: weavon_core::shared::text_owned(selected),
        }]);
        let parent = std::mem::take(context.span_table_mut());
        let (parent_styles, parent_styles_truncated) = context.take_html_head_styles();
        let result = reader
            .read(&sources, &options, context)
            .map_err(crate::BoxError::from)
            .and_then(|mut included| {
                self.stack.push(path.to_owned());
                let result = self.expand_document(
                    &mut included.blocks,
                    &parent_dir(path),
                    &mut included.meta,
                    context,
                );
                self.stack.pop();
                let spans = result?.map(|mut file| {
                    file.name = path.to_owned();
                    file.text = sources
                        .0
                        .into_iter()
                        .next()
                        .map(|source| source.text.into_string())
                        .unwrap_or_default();
                    file.skipped = skipped;
                    Arc::new(file)
                });
                Ok((included.blocks, included.meta, spans))
            });
        context.set_html_head_styles(parent_styles, parent_styles_truncated);
        *context.span_table_mut() = parent;
        result
    }

    /// Checks that a file is in the root folder. A host with real files
    /// also compares the paths with their links resolved.
    fn check_root(&self, file: &str, path: &str, context: &mut Context) -> Result<()> {
        let mut inside = false;
        if !is_absolute_path(file) {
            let absolute = match &self.working_dir {
                Some(cwd) if !is_absolute_path(path) => join_path(cwd, path),
                _ => join_path("", path),
            };
            let lexical_inside = is_within(&absolute, &self.root);
            inside = if let Some(root) = &self.canonical_root {
                match context.host().canonical_path(&absolute) {
                    Ok(real) => is_within(&real, root),
                    // A missing file gives the read error later when lexically inside
                    // (or when its parent resolves inside `root`, e.g. under Windows 8.3
                    // short-path aliases where `self.root` and `cwd` spell the same folder
                    // differently).
                    Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => false,
                    Err(_) => {
                        lexical_inside
                            || (!path.split(['/', '\\']).any(|part| part == "..")
                                && context
                                    .host()
                                    .canonical_path(&parent_dir(&absolute))
                                    .is_ok_and(|real_parent| is_within(&real_parent, root)))
                    }
                }
            } else {
                lexical_inside
            };
        }
        if inside {
            return Ok(());
        }
        Err(fail(
            context,
            "E_INCLUDE_OUTSIDE_ROOT",
            format!(
                "the included file {file} is outside the include root {}",
                self.root
            ),
            "use a relative path inside the root folder, or give --include-root DIR or --allow-include-outside",
        ))
    }

    /// Checks that `depth` more levels below the current file stay within
    /// `max_depth`.
    fn check_depth(&self, depth: usize, path: &str, context: &mut Context) -> Result<()> {
        let root = usize::from(self.options.source_file.is_some());
        if (self.stack.len() + depth - 1).saturating_sub(root) >= self.options.max_depth {
            return Err(fail(
                context,
                "E_INCLUDE_DEPTH",
                format!(
                    "the include depth limit of {} is reached at {path}",
                    self.options.max_depth
                ),
                "use fewer nested includes, or set a higher depth limit",
            ));
        }
        Ok(())
    }

    /// Adds expansions and bytes to the budget, and fails when the budget
    /// is used up.
    fn spend(
        &mut self,
        expansions: usize,
        bytes: usize,
        path: &str,
        context: &mut Context,
    ) -> Result<()> {
        self.expansions = self.expansions.saturating_add(expansions);
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        if self.expansions > self.options.max_expansions {
            return Err(fail(
                context,
                "E_INCLUDE_BUDGET",
                format!(
                    "the include budget of {} expansions is used up at {path}",
                    self.options.max_expansions
                ),
                "include each file fewer times",
            ));
        }
        if self.total_bytes > self.max_total_bytes {
            return Err(fail(
                context,
                "E_INCLUDE_BUDGET",
                format!(
                    "the include budget of {} bytes is used up at {path}",
                    self.max_total_bytes
                ),
                "include less text",
            ));
        }
        Ok(())
    }
}
