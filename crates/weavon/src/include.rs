//! File transclusion, the native extension `x_include` (ADR 34 item 5).
//!
//! Two directive forms put the content of another file in place of the
//! directive:
//!
//! - A fenced div with the class `include` and the attribute `file`:
//!
//!   ```markdown
//!   ::: {.include file="chapter.md" shift-headings="1"}
//!   :::
//!   ```
//!
//! - A paragraph that holds only `!include PATH [KEY=VALUE ...]` or
//!   `{{< include PATH >}}`.
//!
//! The attributes are `lines` (`10-20`, `10-` or `-20`, from line 1, both
//! ends included), `start` and `end` (marker text: the content starts after
//! the first line with the `start` text and stops before the next line with
//! the `end` text), `code` (the text becomes a code block of that language),
//! `shift-headings` (a number to add to each heading level), `dedent`
//! (`true` removes the common indent) and `format` (the reader of the file).
//! Data files (`.csv`, `.tsv`, `.xlsx`, `.json`, or explicit `format`) turn
//! into bounded Pandoc tables with optional `header`, `limit`, `columns`,
//! `caption`, `sheet`, `range` (Excel A1), and `pointer` (RFC 6901)
//! attributes.
//!
//! Each read goes through [`weavon_core::Host::read_file_limited`], so the
//! sandbox and a virtual file system apply. A relative path starts at the
//! folder of the file that holds the directive.
//!
//! An included file must be in the root folder ([`IncludeOptions::root`],
//! by default the folder of the root document). An absolute path, a path
//! that leaves the root with `..`, and a symbolic link that points out of
//! the root give `E_INCLUDE_OUTSIDE_ROOT`. The reader of an included
//! document, for example the `.. include::` of reStructuredText, also reads
//! only files in the root. The number of expansions and the
//! total size of the included text have a budget (`E_INCLUDE_BUDGET`), and
//! each file selection is read and parsed one time only.

pub(crate) mod data;

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc};
use weavon_core::{
    CapabilityPolicy, CompatMode, Context, Diagnostic, Error, Host, PolicyHost, ProgressEvent,
    ReaderOptions, Source, Sources, Stage, default_extensions,
};

use crate::{BoxError, WeavonResult as Result};

use self::data::{DataFormat, JsonOutcome, TableSpec};
use crate::formats;
use crate::util::{child_block_lists_mut, is_absolute_path, join_path, parent_dir, stringify};

/// The class of a fenced div include directive.
pub const INCLUDE_CLASS: &str = "include";

/// The settings of [`expand_includes`].
#[derive(Debug, Clone)]
pub struct IncludeOptions {
    /// The largest nesting depth of included files. The default is 16.
    pub max_depth: usize,
    /// The folder of the root document. A relative path in the root
    /// document starts here. `None` uses the folder of `source_file`, or the
    /// working folder of the host.
    pub base_dir: Option<String>,
    /// The path of the root document, for cycle detection and messages.
    pub source_file: Option<String>,
    /// The reader settings for included Markdown files. Empty extensions
    /// mean the defaults of `markdown`.
    pub reader_options: ReaderOptions,
    /// The folder that each included file must be in. `None` uses the
    /// folder of the root document (see `base_dir`).
    pub root: Option<String>,
    /// Permits absolute paths and files outside `root`. The default is
    /// `false`.
    pub allow_outside_root: bool,
    /// The largest number of include expansions of one document. The
    /// default is 1,000.
    pub max_expansions: usize,
    /// The largest total size, in bytes, of the included text. `None` uses
    /// `context.limits.max_input_size`.
    pub max_total_bytes: Option<usize>,
}

impl Default for IncludeOptions {
    fn default() -> Self {
        IncludeOptions {
            max_depth: 16,
            base_dir: None,
            source_file: None,
            reader_options: ReaderOptions::default(),
            root: None,
            allow_outside_root: false,
            max_expansions: 1_000,
            max_total_bytes: None,
        }
    }
}

/// The largest size of one included file, in bytes.
const MAX_INCLUDE_BYTES: u64 = 64 << 20;

/// Replaces each include directive of `doc` with the content of its file.
///
/// The function works recursively, merges the metadata of each included
/// document into its parent (a key of the parent wins), and returns the
/// path of each included file once, in the order of the first include.
///
/// # Errors
///
/// A file that cannot be read, a bad directive, a depth above
/// `max_depth`, an include cycle, a file outside the root and a used-up
/// budget give an error. Each error also adds a [`Diagnostic`] to
/// `context`; a cycle gives `E_INCLUDE_CYCLE` with the whole chain, for
/// example `a.md -> b.md -> a.md`.
pub fn expand_includes(
    doc: &mut Pandoc,
    options: &IncludeOptions,
    context: &mut Context,
) -> weavon_core::Result<Vec<String>> {
    context.report_progress(&ProgressEvent::new(Stage::Include));
    let mut reader_options = options.reader_options.clone();
    if reader_options.extensions.is_empty() {
        reader_options.extensions = default_extensions("markdown");
    }
    let base_dir = options.base_dir.clone().unwrap_or_else(|| {
        options
            .source_file
            .as_deref()
            .map(parent_dir)
            .unwrap_or_default()
    });
    let root = options.root.clone().unwrap_or_else(|| base_dir.clone());
    let working_dir = context
        .host()
        .working_directory()
        .ok()
        .map(weavon_ast::Text::into_string);
    let absolute = |path: &str| match &working_dir {
        Some(cwd) if !is_absolute_path(path) => join_path(cwd, path),
        _ => join_path("", path),
    };
    let root_absolute = absolute(&root);
    let canonical_root = context
        .host()
        .canonical_path(&root_absolute)
        .ok()
        .map(weavon_ast::Text::into_string);
    let max_total_bytes = options
        .max_total_bytes
        .unwrap_or_else(|| usize::try_from(context.limits.max_input_size).unwrap_or(usize::MAX));
    let mut state = State {
        options,
        reader_options,
        working_dir,
        root: root_absolute,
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
    };
    let mut blocks = std::mem::take(&mut doc.blocks);
    let confine_to = match (&state.canonical_root, options.allow_outside_root) {
        (Some(root), false) => Some(root.clone()),
        _ => None,
    };
    let mut expand =
        |context: &mut Context| state.expand_list(&mut blocks, &base_dir, &mut doc.meta, context);
    let result = match confine_to {
        Some(root) => context.with_host_layer(
            |lent| {
                let mut policy = CapabilityPolicy::deny_all().allow_read_root(&root);
                policy.sandboxed = lent.is_sandboxed();
                Box::new(PolicyHost::new(lent, policy))
            },
            expand,
        ),
        None => expand(context),
    };
    doc.blocks = blocks;
    result?;
    Ok(state.included)
}

/// One include directive.
#[derive(Debug, Default, PartialEq, Eq)]
struct Directive {
    id: String,
    file: String,
    lines: Option<String>,
    start: Option<String>,
    end: Option<String>,
    code: Option<String>,
    shift_headings: Option<String>,
    dedent: bool,
    format: Option<String>,
    header: Option<String>,
    limit: Option<String>,
    columns: Option<String>,
    caption: Option<String>,
    sheet: Option<String>,
    range: Option<String>,
    pointer: Option<String>,
}

impl Directive {
    fn from_pairs<'a>(
        id: String,
        file: String,
        pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Directive {
        let mut directive = Directive {
            id,
            file,
            ..Directive::default()
        };
        for (key, value) in pairs {
            let value = Some(value.to_owned());
            match key {
                "lines" => directive.lines = value,
                "start" => directive.start = value,
                "end" => directive.end = value,
                "code" => directive.code = value,
                "shift-headings" => directive.shift_headings = value,
                "dedent" => directive.dedent = value.as_deref() != Some("false"),
                "format" => directive.format = value,
                "header" => directive.header = value,
                "limit" => directive.limit = value,
                "columns" => directive.columns = value,
                "caption" => directive.caption = value,
                "sheet" => directive.sheet = value,
                "range" => directive.range = value,
                "pointer" => directive.pointer = value,
                _ => {}
            }
        }
        directive
    }

    fn table_spec(&self) -> TableSpec<'_> {
        TableSpec {
            id: &self.id,
            header: self.header.as_deref(),
            limit: self.limit.as_deref(),
            columns: self.columns.as_deref(),
            caption: self.caption.as_deref(),
            sheet: self.sheet.as_deref(),
            range: self.range.as_deref(),
            pointer: self.pointer.as_deref(),
        }
    }

    /// Reads a fenced div directive.
    fn from_div(attr: &Attr) -> Option<Directive> {
        if !attr.has_class(INCLUDE_CLASS) {
            return None;
        }
        let file = attr.get("file")?.trim().to_owned();
        let pairs = attr
            .attributes
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()));
        Some(Directive::from_pairs(attr.id.to_string(), file, pairs))
    }

    /// Reads a paragraph directive: `!include PATH KEY=VALUE...` or
    /// `{{< include PATH KEY=VALUE... >}}`.
    fn from_inlines(inlines: &[Inline]) -> Option<Directive> {
        let text = directive_text(inlines);
        let text = text.trim();
        let rest = if let Some(rest) = text.strip_prefix("!include ") {
            rest
        } else {
            let inner = text.strip_prefix("{{<")?.strip_suffix(">}}")?;
            let rest = inner.trim().strip_prefix("include")?;
            if !rest.starts_with(char::is_whitespace) {
                return None;
            }
            rest
        };
        let words = split_directive_args(rest);
        let (file, args) = words.split_first()?;
        let file = strip_quotes(file).to_owned();
        let pairs: Vec<(&str, &str)> = args
            .iter()
            .filter_map(|arg| {
                let (key, value) = arg.split_once('=')?;
                Some((key, strip_quotes(value)))
            })
            .collect();
        Some(Directive::from_pairs(String::new(), file, pairs))
    }

    fn from_block(block: &Block) -> Option<Directive> {
        match block {
            Block::Div(b) => {
                let (attr, _) = &**b;
                Directive::from_div(attr)
            }
            Block::Para(inlines) | Block::Plain(inlines) => Directive::from_inlines(inlines),
            _ => None,
        }
    }
}

/// Splits directive arguments on whitespace while keeping quoted values
/// (`key="value with spaces"` or `"path with spaces"`) together.
fn split_directive_args(rest: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in rest.chars() {
        match quote {
            Some(q) if ch == q => {
                current.push(ch);
                quote = None;
            }
            Some(_) => current.push(ch),
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            None if matches!(ch, '"' | '\'') => {
                quote = Some(ch);
                current.push(ch);
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}

fn strip_quotes(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| value.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(value)
}

/// Converts directive paragraph inlines back to raw directive text, preserving
/// Markdown syntax tokens such as `~...~` (subscript) that occur inside RFC
/// 6901 JSON Pointers (`~0`/`~1`).
fn directive_text(inlines: &[Inline]) -> String {
    fn push(out: &mut String, inlines: &[Inline]) {
        for inline in inlines {
            match inline {
                Inline::Subscript(children) => {
                    out.push('~');
                    push(out, children);
                    out.push('~');
                }
                Inline::Strikeout(children) => {
                    out.push_str("~~");
                    push(out, children);
                    out.push_str("~~");
                }
                Inline::Superscript(children) => {
                    out.push('^');
                    push(out, children);
                    out.push('^');
                }
                Inline::Quoted(quote, children) => {
                    let mark = match quote {
                        weavon_ast::QuoteType::SingleQuote => '\'',
                        weavon_ast::QuoteType::DoubleQuote => '"',
                    };
                    out.push(mark);
                    push(out, children);
                    out.push(mark);
                }
                Inline::RawInline(bx) if bx.0.as_str() == "tex" => {
                    // Markdown parses Windows path segments such as `\Users` as TeX commands;
                    // keep them verbatim so `!include C:\...` retains the full path.
                    out.push_str(&bx.1);
                }
                other => out.push_str(&stringify(std::slice::from_ref(other))),
            }
        }
    }
    let mut out = String::new();
    push(&mut out, inlines);
    out
}

struct State<'a> {
    options: &'a IncludeOptions,
    reader_options: ReaderOptions,
    /// The working folder of the host, for relative paths.
    working_dir: Option<String>,
    /// The absolute root folder.
    root: String,
    /// The root folder with its links resolved, when the host has real files.
    canonical_root: Option<String>,
    max_total_bytes: usize,
    /// The number of expansions so far.
    expansions: usize,
    /// The size of the included text so far, in bytes.
    total_bytes: usize,
    /// The largest stack length so far.
    deepest: usize,
    /// The path of each expansion, in order, with repeats.
    visits: Vec<String>,
    /// The expanded content of each file selection.
    cache: Vec<(CacheKey, Expanded)>,
    /// The chain of open files, the root first.
    stack: Vec<String>,
    included: Vec<String>,
}

/// A file and the directive attributes that select and parse its text.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CacheKey {
    id: String,
    path: String,
    lines: Option<String>,
    start: Option<String>,
    end: Option<String>,
    code: Option<String>,
    dedent: bool,
    format: Option<String>,
    header: Option<String>,
    limit: Option<String>,
    columns: Option<String>,
    caption: Option<String>,
    sheet: Option<String>,
    range: Option<String>,
    pointer: Option<String>,
}

/// The content of one expansion, with its nested expansions, and the cost
/// of the expansion.
#[derive(Debug, Clone)]
struct Expanded {
    blocks: Vec<Block>,
    meta: Meta,
    /// The number of expansions, the first one included.
    expansions: usize,
    /// The size of the included text, in bytes.
    bytes: usize,
    /// The paths of the expansions, the first one included.
    visits: Vec<String>,
    /// The nesting depth, 1 for a file without includes.
    depth: usize,
}

impl State<'_> {
    /// Expands the directives of a list of blocks, and the directives in
    /// each nested list.
    fn expand_list(
        &mut self,
        blocks: &mut Vec<Block>,
        dir: &str,
        meta: &mut Meta,
        context: &mut Context,
    ) -> Result<()> {
        let mut index = 0;
        while index < blocks.len() {
            if let Some(directive) = Directive::from_block(&blocks[index]) {
                let replacement = self.include(&directive, dir, meta, context)?;
                let count = replacement.len();
                blocks.splice(index..=index, replacement);
                index += count;
                continue;
            }
            for list in child_block_lists_mut(&mut blocks[index]) {
                self.expand_list(list, dir, meta, context)?;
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
    ) -> Result<Vec<Block>> {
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
                format!("include cycle: {chain}"),
                "remove one include directive of the chain",
            ));
        }
        self.check_depth(1, &path, context)?;
        let key = CacheKey {
            id: directive.id.clone(),
            path: path.clone(),
            lines: directive.lines.clone(),
            start: directive.start.clone(),
            end: directive.end.clone(),
            code: directive.code.clone(),
            dedent: directive.dedent,
            format: directive.format.clone(),
            header: directive.header.clone(),
            limit: directive.limit.clone(),
            columns: directive.columns.clone(),
            caption: directive.caption.clone(),
            sheet: directive.sheet.clone(),
            range: directive.range.clone(),
            pointer: directive.pointer.clone(),
        };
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
        if let Some(shift) = &directive.shift_headings {
            let shift: i64 = shift.trim().parse().map_err(|_| {
                fail(
                    context,
                    "E_INCLUDE_DIRECTIVE",
                    format!("{path}: `shift-headings` is not a number: {shift}"),
                    "use a whole number, for example `shift-headings=1`",
                )
            })?;
            shift_headings(&mut blocks, shift);
        }
        for (key, value) in expanded.meta.0 {
            meta.0.entry(key).or_insert(value);
        }
        Ok(blocks)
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
                    format!("cannot read the included file {path}: {error}"),
                    "check the path; a relative path starts at the folder of the including file",
                ));
            }
        };
        let data_format = if directive.code.is_none() {
            DataFormat::detect(&path, directive.format.as_deref())
        } else {
            None
        };
        if !data_format.is_some_and(DataFormat::is_binary)
            && std::str::from_utf8(&bytes_read).is_err()
            && weavon_core::is_binary_input(&bytes_read)
        {
            return Err(weavon_core::input_not_text_error(&path).into());
        }
        let (blocks, meta) = if let Some(data_fmt) = data_format {
            if !self.included.contains(&path) {
                self.included.push(path.clone());
            }
            self.deepest = self.deepest.max(stack_len + 1);
            let spec = directive.table_spec();
            let has_text_select = directive.lines.is_some()
                || directive.start.is_some()
                || directive.end.is_some()
                || directive.dedent;
            if data_fmt.is_binary() {
                self.spend(0, bytes_read.len(), &path, context)?;
                let blocks = data::parse_xlsx(&bytes_read, &spec, &path, context)?;
                (blocks, Meta::default())
            } else if data_fmt == DataFormat::Json {
                let has_json_table_attrs = directive.format.is_some() || spec.has_table_attrs();
                if !has_json_table_attrs {
                    let text = String::from_utf8_lossy(&bytes_read);
                    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
                    let selected = if has_text_select {
                        std::borrow::Cow::Owned(select_text(text, directive).map_err(
                            |message| {
                                fail(
                                    context,
                                    "E_INCLUDE_DIRECTIVE",
                                    format!("{path}: {message}"),
                                    "check the `lines`, `start` and `end` attributes",
                                )
                            },
                        )?)
                    } else {
                        std::borrow::Cow::Borrowed(text)
                    };
                    self.spend(0, selected.len(), &path, context)?;
                    // A JSON table without `pointer` must be a top-level array `[...]`.
                    // Objects (including deeply nested Pandoc AST JSON) and text-selected
                    // non-arrays go straight to the regular Pandoc JSON reader so the
                    // table depth/value cap never rejects valid Pandoc AST JSON.
                    if selected.trim_start().starts_with('[') {
                        match data::parse_json(selected.as_bytes(), &spec, &path, context)? {
                            JsonOutcome::Blocks(blocks) => (blocks, Meta::default()),
                            JsonOutcome::PandocAst => self.parse_text_document(
                                selected.into_owned(),
                                "json",
                                &path,
                                context,
                            )?,
                        }
                    } else {
                        self.parse_text_document(selected.into_owned(), "json", &path, context)?
                    }
                } else {
                    self.spend(0, bytes_read.len(), &path, context)?;
                    match data::parse_json(&bytes_read, &spec, &path, context)? {
                        JsonOutcome::Blocks(blocks) => (blocks, Meta::default()),
                        JsonOutcome::PandocAst => {
                            let text = String::from_utf8_lossy(&bytes_read);
                            let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
                            self.parse_text_document(text.to_owned(), "json", &path, context)?
                        }
                    }
                }
            } else {
                let decoded = data::decode_delimited_bytes(&bytes_read, &path, context)?;
                let selected = if has_text_select {
                    std::borrow::Cow::Owned(select_text(&decoded, directive).map_err(
                        |message| {
                            fail(
                                context,
                                "E_INCLUDE_DIRECTIVE",
                                format!("{path}: {message}"),
                                "check the `lines`, `start` and `end` attributes",
                            )
                        },
                    )?)
                } else {
                    decoded
                };
                self.spend(0, selected.len(), &path, context)?;
                let blocks = data::parse_delimited(&selected, data_fmt, &spec, &path, context)?;
                (blocks, Meta::default())
            }
        } else {
            let text = String::from_utf8_lossy(&bytes_read);
            let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
            let selected = select_text(text, directive).map_err(|message| {
                fail(
                    context,
                    "E_INCLUDE_DIRECTIVE",
                    format!("{path}: {message}"),
                    "check the `lines`, `start` and `end` attributes",
                )
            })?;
            self.spend(0, selected.len(), &path, context)?;
            if !self.included.contains(&path) {
                self.included.push(path.clone());
            }
            self.deepest = self.deepest.max(stack_len + 1);
            if let Some(language) = &directive.code {
                let classes = if language.is_empty() {
                    Vec::new()
                } else {
                    vec![weavon_core::shared::text_from(language)]
                };
                let code = selected.trim_end_matches('\n');
                (
                    vec![Block::code_block(
                        Attr::new("", classes, vec![]),
                        weavon_core::shared::text_from(code),
                    )],
                    Meta::default(),
                )
            } else {
                let format = directive
                    .format
                    .clone()
                    .unwrap_or_else(|| format_for_path(&path).to_owned());
                self.parse_text_document(selected, &format, &path, context)?
            }
        };
        Ok(Expanded {
            blocks,
            meta,
            expansions: self.expansions - expansions,
            bytes: self.total_bytes - bytes,
            visits: self.visits.get(visits..).unwrap_or_default().to_vec(),
            depth: self.deepest.saturating_sub(stack_len).max(1),
        })
    }

    fn parse_text_document(
        &mut self,
        selected: String,
        format: &str,
        path: &str,
        context: &mut Context,
    ) -> Result<(Vec<Block>, Meta)> {
        let reader = formats::text_reader_with_mode(format, CompatMode::Native)
            .ok_or_else(|| Error::UnknownReader(weavon_core::shared::text_from(format)))?;
        let mut options = self.reader_options.clone();
        if format != "markdown" {
            options.extensions = default_extensions(format);
        }
        let sources = Sources(vec![Source {
            name: weavon_core::shared::text_from(path),
            text: weavon_core::shared::text_owned(selected),
        }]);
        // The span table holds the spans of the parent file. An included
        // file has other offsets, so its read records no spans.
        let track = context.track_source_spans();
        context.set_track_source_spans(false);
        let included = reader.read(&sources, &options, context);
        context.set_track_source_spans(track);
        let mut included = included?;
        self.stack.push(path.to_owned());
        let mut blocks = std::mem::take(&mut included.blocks);
        let result = self.expand_list(&mut blocks, &parent_dir(path), &mut included.meta, context);
        self.stack.pop();
        result?;
        Ok((blocks, included.meta))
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

/// Normalizes Windows verbatim prefixes, drive letter casing, and path
/// separators so containment checks work identically for `\\?\C:\...`,
/// `C:\...`, `C:/...`, and POSIX paths.
fn containment_key(path: &str) -> String {
    let (windows_like, stripped) = if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        (true, format!("//{rest}"))
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        (true, rest.to_owned())
    } else {
        let b = path.as_bytes();
        let has_drive = b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'/' | b'\\');
        (cfg!(windows) || has_drive, path.to_owned())
    };
    let mut normalized = if windows_like {
        stripped.replace('\\', "/")
    } else {
        stripped
    };
    let bytes = normalized.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_lowercase() && bytes[1] == b':' {
        let upper = char::from(bytes[0].to_ascii_uppercase());
        normalized.replace_range(0..1, &upper.to_string());
    }
    normalized
}

/// Returns `true` when `path` is `root` or a path below it. Both paths are
/// normalized.
pub(crate) fn is_within(path: &str, root: &str) -> bool {
    let path = containment_key(path);
    let root = containment_key(root);
    if root == "/" {
        return path.starts_with('/');
    }
    let rb = root.as_bytes();
    if rb.len() == 3 && rb[0].is_ascii_alphabetic() && rb[1] == b':' && rb[2] == b'/' {
        return path.starts_with(&root);
    }
    let root = root.trim_end_matches('/');
    if root.is_empty() || root == "." {
        return !is_absolute_path(&path) && path != ".." && !path.starts_with("../");
    }
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Records an error diagnostic and returns the matching error.
#[cold]
#[inline(never)]
fn fail(context: &mut Context, code: &str, message: String, help: &str) -> BoxError {
    context.emit_diagnostic(Diagnostic::error(code, message.clone()).with_help(help));
    BoxError(Box::new(Error::App(message.into())))
}

/// Returns the reader name for a file extension. Markdown is the default.
fn format_for_path(path: &str) -> &'static str {
    let extension = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "html" | "htm" => "html",
        "tex" | "latex" => "latex",
        "rst" => "rst",
        "org" => "org",
        "json" => "json",
        "typ" => "typst",
        "adoc" | "asciidoc" => "asciidoc",
        "dj" | "djot" => "djot",
        _ => "markdown",
    }
}

/// Applies `lines`, then `start` and `end`, then `dedent`.
fn select_text(text: &str, directive: &Directive) -> std::result::Result<String, String> {
    let mut lines: Vec<&str> = text.lines().collect();
    if let Some(range) = &directive.lines {
        let (first, last) = parse_line_range(range, lines.len())?;
        lines = lines
            .get(first..last)
            .map(<[&str]>::to_vec)
            .unwrap_or_default();
    }
    if let Some(start) = &directive.start {
        let at = lines
            .iter()
            .position(|line| line.contains(start.as_str()))
            .ok_or_else(|| format!("the start marker `{start}` is not in the file"))?;
        lines.drain(..=at);
    }
    if let Some(end) = &directive.end {
        let at = lines
            .iter()
            .position(|line| line.contains(end.as_str()))
            .ok_or_else(|| format!("the end marker `{end}` is not in the file"))?;
        lines.truncate(at);
    }
    let lines = if directive.dedent {
        dedent(&lines)
    } else {
        lines.iter().map(|line| (*line).to_owned()).collect()
    };
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    Ok(out)
}

/// Reads `10-20`, `10-`, `-20` or `10` as a range of line indexes. The end
/// is exclusive and at most `count`.
fn parse_line_range(range: &str, count: usize) -> std::result::Result<(usize, usize), String> {
    let bad = || format!("`lines` is not a range such as `10-20`: {range}");
    let number = |text: &str| -> std::result::Result<Option<usize>, String> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(None);
        }
        match text.parse::<usize>() {
            Ok(0) | Err(_) => Err(bad()),
            Ok(n) => Ok(Some(n)),
        }
    };
    let (first, last) = match range.split_once('-') {
        Some((first, last)) => (number(first)?, number(last)?),
        None => {
            let line = number(range)?.ok_or_else(bad)?;
            (Some(line), Some(line))
        }
    };
    let first = first.unwrap_or(1) - 1;
    let last = last.unwrap_or(count).min(count);
    if first > last {
        return Err(bad());
    }
    Ok((first, last))
}

/// Removes the indent that all lines with text have in common.
fn dedent(lines: &[&str]) -> Vec<String> {
    let indent = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start_matches([' ', '\t']).len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|line| line.get(indent..).unwrap_or("").to_owned())
        .collect()
}

/// Adds `shift` to each heading level, within 1 to 6.
fn shift_headings(blocks: &mut [Block], shift: i64) {
    for block in blocks {
        if let Block::Header(b) = block {
            let (level, _, _) = &mut **b;
            *level = (*level + shift).clamp(1, 6);
        }
        for list in child_block_lists_mut(block) {
            shift_headings(list, shift);
        }
    }
}

#[cfg(test)]
mod tests;
