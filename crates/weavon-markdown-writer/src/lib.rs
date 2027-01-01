//! The Markdown writer family of Weavon.
//!
//! One writer gives the output of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> for the formats `markdown`,
//! `markdown_strict`, `markdown_phpextra`, `markdown_mmd`, `markdown_github`,
//! `gfm`, `commonmark`, `commonmark_x`, `plain` and `markua`. The extensions
//! in [`WriterOptions::extensions`] select most of the syntax. The variant of
//! the format selects the rest.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use weavon_ast::slicing::CellExt as _;
use weavon_ast::slicing::SliceExt as _;

use weavon_core::shared::{IntoText, text_from};
mod blocks;
mod caption;
#[cfg(test)]
mod conformance_tests;
mod entities;
mod escape;
mod html;
mod inlines;
#[cfg(test)]
mod limit_tests;
mod llm;
mod mdx;
#[cfg(test)]
mod native_tests;
mod out;
mod ssg;
mod standalone;
mod tables;
mod uri;

pub use llm::{llm_markdown_extensions, write_llm_markdown};
pub use ssg::{SsgDialect, write_ssg_markdown};
pub use tables::render_grid_table;
#[doc(hidden)]
pub use uri::{autolink_label, escape_uri};

use std::time::Instant;

use weavon_ast::{Attr, Block, Inline, Pandoc, SortCold as _, Target, Text};
use weavon_core::{
    CancelToken, Context, Error, Extension, Extensions, FormatId, LogMessage, ReferenceLocation,
    WrapOption, Writer, WriterOptions,
};
use weavon_layout::{Tape, tape_to_doc};

use crate::escape::Escapes;
use crate::out::{Mark, Out};

type Result<T> = std::result::Result<T, weavon_core::error::BoxError>;

/// The syntax family of an output format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Variant {
    /// Pandoc Markdown and its variants such as `markdown_strict`.
    Markdown,
    /// `commonmark`, `commonmark_x` and `gfm`.
    Commonmark,
    /// `plain`.
    Plain,
    /// `markua`.
    Markua,
}

/// The output dialect: the standard writers, or a native writer that
/// renders callouts in its own syntax.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialect {
    /// The writers of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
    Standard,
    /// Clean Markdown for language models ([`write_llm_markdown`]).
    Llm,
    /// The Markdown of a static site generator ([`write_ssg_markdown`]).
    Ssg(SsgDialect),
}

/// Returns the writer for a format name of this crate.
pub fn writer(format: &str) -> Option<Writer> {
    let variant = match FormatId::from_name(format) {
        Some(
            FormatId::Markdown
            | FormatId::MarkdownStrict
            | FormatId::MarkdownPhpextra
            | FormatId::MarkdownMmd
            | FormatId::MarkdownGithub,
        ) => Variant::Markdown,
        Some(FormatId::Gfm | FormatId::Commonmark | FormatId::CommonmarkX) => Variant::Commonmark,
        Some(FormatId::Plain) => Variant::Plain,
        Some(FormatId::Markua) => Variant::Markua,
        _ => return None,
    };
    Some(Writer::text_tagged(
        variant as u8,
        true,
        write_variant_tagged,
    ))
}

fn write_variant_tagged(
    tag: u8,
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> weavon_core::Result<Text> {
    let variant = match tag {
        0 => Variant::Markdown,
        1 => Variant::Commonmark,
        2 => Variant::Plain,
        _ => Variant::Markua,
    };
    write(doc, options, context, variant)
}

/// Renders a document as a Pandoc Markdown fragment in the forms that the
/// Markdown reader reads back to the same document tree (for `weavon fmt`).
///
/// The output differs from the `markdown` writer of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> in four
/// places. An identifier that cannot follow `#` uses the quoted `id` form.
/// Curly quotes in text stay curly, so that they do not become
/// quoted text. Two ordered lists with different number styles have no
/// separator comment. Two `Plain` blocks in a list item have a blank line
/// between them.
///
/// # Errors
///
/// The errors of the `markdown` writer.
pub fn write_round_trip_markdown(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> weavon_core::Result<Text> {
    let mut w = W::for_context(options, Variant::Markdown, context);
    w.round_trip = true;
    w.document(&doc.blocks)?;
    let body = w.finish()?;
    for message in std::mem::take(&mut w.messages) {
        context.report(message);
    }
    Ok(body)
}

/// Renders a document as a fragment.
fn write(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
    variant: Variant,
) -> weavon_core::Result<Text> {
    write_dialect(doc, options, context, variant, Dialect::Standard)
}

/// Renders a document in a dialect. Without a template, an SSG dialect
/// writes the metadata as YAML front matter before the body.
pub(crate) fn write_dialect(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
    variant: Variant,
    dialect: Dialect,
) -> weavon_core::Result<Text> {
    let mut w = W::for_context(options, variant, context);
    w.dialect = dialect;
    let blocks = match doc.blocks.split_last() {
        Some((Block::Div(b), rest)) if b.0.id == "refs" && w.has(Extension::Citations) => rest,
        _ => &doc.blocks,
    };
    let output = match &options.template {
        Some(template) => w.standalone(doc, blocks, template, context)?,
        None => {
            // Pandoc converts the metadata before the body, also for a
            // fragment, so the notes of the metadata take the first numbers.
            let mut meta = w.meta_context(&doc.meta)?;
            meta.0.remove("meta-json");
            let front_matter = match dialect {
                Dialect::Ssg(_) if !doc.meta.0.is_empty() => w.title_block(&meta),
                _ => None,
            };
            if options.table_of_contents {
                let _ = w.toc(blocks)?;
            }
            if let Some(front_matter) = front_matter {
                w.out.doc(&front_matter);
                w.out.blankline();
            }
            w.document(blocks)?;
            w.finish()?
        }
    };
    for message in std::mem::take(&mut w.messages) {
        context.report(message);
    }
    Ok(output)
}

#[cfg(test)]
fn without_final_line(mut text: Text) -> Text {
    if text.ends_with('\n') && !text.ends_with("\n\n") {
        text.pop();
    }
    text
}

/// The line width of the output, or `None` for lines without a limit.
/// `hard_line_breaks` disables wrapping in non-plain formats because any
/// inserted wrap would become a hard line break.
pub(crate) fn line_width_for(options: &WriterOptions, variant: Variant) -> Option<usize> {
    if variant != Variant::Plain && options.extensions.contains(Extension::HardLineBreaks) {
        return None;
    }
    match options.wrap_text {
        WrapOption::WrapAuto => usize::try_from(options.columns).ok(),
        WrapOption::WrapNone | WrapOption::WrapPreserve => None,
    }
}

/// A link reference: the label, the target and the prefixed attributes.
pub(crate) struct LinkRef {
    pub label: Text,
    pub target: Target,
    pub attr: Attr,
}

/// The target of a link reference: the URL, the title and the attributes
/// text of the element.
pub(crate) type RefKey = (Text, Text, Text);

/// The content of a note that waits for output.
pub(crate) enum NoteBody {
    /// A copy of a note outside the notes that are being written.
    Owned(Vec<Block>),
    /// A note inside a note that is being written, by its [`note_key`].
    /// The writer takes the content from the outer note without a copy.
    Inner(usize),
}

/// A note that waits for output.
pub(crate) struct PendingNote {
    pub body: NoteBody,
    pub state: NoteState,
}

/// The number of a waiting note, its nesting depth and the changes of its
/// position: the text of a heading or of upper-case text changes the text
/// of its notes too.
pub(crate) struct NoteState {
    pub number: usize,
    pub depth: usize,
    pub upper: bool,
    pub breaks_as_spaces: bool,
}

/// Non-generic collision-safe hash bucket index over a parallel `Vec` of entries.
/// Preserves O(1) expected lookup, insert, and LIFO truncate without
/// monomorphizing `HashMap` for each key/value type.
pub(crate) struct HashIndex {
    heads: Vec<usize>,
    next: Vec<usize>,
    hashes: Vec<u64>,
    #[cfg(test)]
    pub(crate) probes: std::cell::Cell<usize>,
}

const EMPTY_SLOT: usize = usize::MAX;

impl HashIndex {
    pub(crate) const fn new() -> Self {
        Self {
            heads: Vec::new(),
            next: Vec::new(),
            hashes: Vec::new(),
            #[cfg(test)]
            probes: std::cell::Cell::new(0),
        }
    }

    pub(crate) fn find(&self, hash: u64, mut matches: impl FnMut(usize) -> bool) -> Option<usize> {
        let len = self.heads.len();
        if len == 0 {
            return None;
        }
        let mut idx = self.heads.copy_at((hash as usize) & (len - 1));
        while idx != EMPTY_SLOT {
            #[cfg(test)]
            self.probes.set(self.probes.get() + 1);
            if self.hashes.copy_at(idx) == hash && matches(idx) {
                return Some(idx);
            }
            idx = self.next.copy_at(idx);
        }
        None
    }

    pub(crate) fn push(&mut self, hash: u64) {
        let id = self.next.len();
        if (id + 1) * 2 > self.heads.len() {
            let new_cap = (self.heads.len() * 2).max(16);
            self.rehash(new_cap);
        }
        let bucket = (hash as usize) & (self.heads.len() - 1);
        let prev_head = self.heads.copy_at(bucket);
        self.next.push(prev_head);
        self.hashes.push(hash);
        *self.heads.at_mut(bucket) = id;
    }

    fn rehash(&mut self, new_cap: usize) {
        self.heads.clear();
        self.heads.resize(new_cap, EMPTY_SLOT);
        let mask = new_cap - 1;
        for (id, &hash) in self.hashes.iter().enumerate() {
            let bucket = (hash as usize) & mask;
            *self.next.at_mut(id) = self.heads.copy_at(bucket);
            *self.heads.at_mut(bucket) = id;
        }
    }

    pub(crate) fn clear(&mut self) {
        self.heads.clear();
        self.next.clear();
        self.hashes.clear();
    }
}

/// The state of one run of the writer.
pub(crate) struct W<'a> {
    pub opts: &'a WriterOptions,
    pub variant: Variant,
    pub dialect: Dialect,
    /// The longest callout fence in the content written last, for the
    /// callout forms that need a longer fence around a nested callout.
    pub callout_fence: usize,
    pub ext: Extensions,
    pub escapes: Escapes,
    pub out: Out,
    /// The notes that wait for output. They are rendered with the other
    /// notes of their section, so that a note inside a note takes the
    /// number after the last waiting note, as in Pandoc.
    pub notes: Vec<PendingNote>,
    /// The number of note numbers given so far.
    pub note_count: usize,
    /// The [`note_key`] of each note directly inside the notes that are
    /// being written, in order.
    pub note_keys: Vec<usize>,
    /// The link references that wait for output.
    pub refs: Vec<LinkRef>,
    pub depth: usize,
    pub max_depth: usize,
    /// The largest number of grid positions (rows times columns) of one table.
    pub max_table_cells: usize,
    /// The bytes of text that the cells of the open tables can still hold.
    pub cell_room: usize,
    pub deadline: Option<Instant>,
    pub cancel: Option<CancelToken>,
    pub messages: Vec<LogMessage>,
    /// `true` inside a table cell.
    pub in_table: bool,
    /// `true` inside a heading.
    pub in_heading: bool,
    /// `true` inside a CommonMark heading that contains a `LineBreak`.
    pub heading_has_breaks: bool,
    /// The number of images written so far.
    pub images: usize,
    /// The number of Markdown `[...]` links written so far.
    pub links: usize,
    /// `true` while rendering children of a collapsed reference link (`[...][]`),
    /// disabling shortcut reference links inside it.
    pub no_shortcut: bool,
    /// `true` while flushing notes and references before a heading under
    /// `--reference-location=section`, preventing nested headings in those
    /// notes from triggering another section flush.
    pub in_section_flush: bool,
    pub image_label_depth: usize,
    pub image_label_repeats: usize,
    /// `true` inside an entry of the table of contents, which drops notes
    /// and writes links as their content.
    pub in_toc: bool,
    /// `true` inside small caps that use upper-case text.
    pub upper: bool,
    /// `true` inside a superscript or subscript, where spaces need a backslash.
    pub in_script: bool,
    /// `true` in a note of a heading, whose line breaks are spaces.
    pub breaks_as_spaces: bool,
    /// Lazy per-document random hash state shared by all [`HashIndex`] tables.
    pub hash_state: Option<std::collections::hash_map::RandomState>,
    /// The text labels of the link references, as [`reference_key`] gives them.
    pub ref_labels: Vec<Text>,
    /// Hash index over [`Self::ref_labels`].
    pub ref_label_index: HashIndex,
    /// Each `(normalized_label, target_key)` pair and its number: 0 for the
    /// target of the text label, else the number of its numbered label.
    pub ref_targets: Vec<(Text, RefKey, u64)>,
    /// Hash index over [`Self::ref_targets`].
    pub ref_target_index: HashIndex,
    /// The label of each target in `refs`.
    pub pending_targets: Vec<(RefKey, Text)>,
    /// Hash index over [`Self::pending_targets`].
    pub pending_target_index: HashIndex,
    /// The first number that can be free for a numbered reference label.
    pub next_ref_number: u64,
    /// Exact integer text labels already claimed by earlier references (for
    /// example `"1"`, but not `"1 "` with trailing whitespace).
    pub used_ref_numbers: std::collections::HashSet<u64>,
    /// The automatic identifiers of the headings written so far.
    pub heading_ids: weavon_core::shared::IdentifierSet,
    /// True while rendering the body of a CriticMarkup `{==…==}` comment
    /// highlight, so an inner partial `.mark` span stays `[…]{.mark}` instead
    /// of emitting nested `{==…==}` delimiters.
    pub in_critic_highlight: bool,
    /// `true` for [`write_round_trip_markdown`].
    pub round_trip: bool,
    /// The number of note contents that the writer copied.
    #[cfg(test)]
    pub note_copies: usize,
    #[cfg(test)]
    pub deadline_checks: std::cell::Cell<usize>,
}

impl<'a> W<'a> {
    pub(crate) fn new(opts: &'a WriterOptions, variant: Variant, max_depth: usize) -> Self {
        W {
            opts,
            variant,
            dialect: Dialect::Standard,
            callout_fence: 0,
            ext: opts.extensions,
            escapes: Escapes::new(variant, opts.extensions, opts.prefer_ascii),
            out: Out::new(line_width_for(opts, variant), usize::MAX),
            notes: Vec::new(),
            note_count: 0,
            note_keys: Vec::new(),
            refs: Vec::new(),
            depth: 0,
            max_depth,
            max_table_cells: weavon_core::Limits::default().max_table_cells,
            cell_room: usize::MAX,
            deadline: None,
            cancel: None,
            messages: Vec::new(),
            in_table: false,
            in_heading: false,
            heading_has_breaks: false,
            in_toc: false,
            images: 0,
            links: 0,
            no_shortcut: false,
            in_section_flush: false,
            image_label_depth: 0,
            image_label_repeats: 0,
            upper: false,
            in_script: false,
            breaks_as_spaces: false,
            hash_state: None,
            ref_labels: Vec::new(),
            ref_label_index: HashIndex::new(),
            ref_targets: Vec::new(),
            ref_target_index: HashIndex::new(),
            pending_targets: Vec::new(),
            pending_target_index: HashIndex::new(),
            next_ref_number: 1,
            used_ref_numbers: std::collections::HashSet::new(),
            heading_ids: weavon_core::shared::IdentifierSet::new(),
            in_critic_highlight: false,
            round_trip: false,
            #[cfg(test)]
            note_copies: 0,
            #[cfg(test)]
            deadline_checks: std::cell::Cell::new(0),
        }
    }

    fn for_context(opts: &'a WriterOptions, variant: Variant, context: &Context) -> Self {
        let mut w = W::new(opts, variant, context.limits.max_nesting_depth);
        w.max_table_cells = context.limits.max_table_cells;
        let limit = usize::try_from(context.limits.max_output_size).unwrap_or(usize::MAX);
        w.out = Out::new(line_width_for(opts, variant), limit);
        w.cell_room = w.out.work_limit();
        w.deadline = context.deadline();
        w.cancel = context.cancel_token().cloned();
        w
    }

    pub(crate) fn check_deadline(&self) -> Result<()> {
        #[cfg(test)]
        self.deadline_checks.set(self.deadline_checks.get() + 1);
        if self.cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
            return Err(Error::Cancelled.into());
        }
        Context::check_deadline_at(self.deadline).map_err(Into::into)
    }

    /// Counts one step. After enough work, the step fails when the output is
    /// over its limit, at a cancel, or at the deadline.
    #[inline(always)]
    pub(crate) fn step(&mut self) -> Result<()> {
        if self.out.step() {
            return self.check_limits();
        }
        Ok(())
    }

    #[cold]
    fn check_limits(&mut self) -> Result<()> {
        if self.out.exceeded() {
            return Err(output_limit_error().into());
        }
        self.out.restart_work();
        self.check_deadline()
    }

    pub(crate) fn has(&self, extension: Extension) -> bool {
        self.ext.contains(extension)
    }

    pub(crate) fn hash_value(&mut self, value: impl std::hash::Hash) -> u64 {
        use std::hash::BuildHasher;
        self.hash_state
            .get_or_insert_with(std::collections::hash_map::RandomState::new)
            .hash_one(value)
    }

    /// The empty comment that separates two elements. MDX has no HTML
    /// comments, so `x_mdx_safe` gives an empty MDX comment.
    pub(crate) fn separator_comment(&self) -> &'static str {
        if self.has(Extension::XMdxSafe) {
            "{/* */}"
        } else {
            "<!-- -->"
        }
    }

    /// Returns `true` when a reference whose label is its text can take the
    /// shortcut form `[text]`. The CommonMark variants have no extension for it.
    pub(crate) fn shortcut_references(&self) -> bool {
        !self.no_shortcut
            && (self.variant == Variant::Commonmark || self.has(Extension::ShortcutReferenceLinks))
    }

    pub(crate) fn plain(&self) -> bool {
        self.variant == Variant::Plain
    }

    /// Counts one nesting level and fails when the document is too deep.
    pub(crate) fn enter(&mut self) -> Result<()> {
        self.step()?;
        self.depth += 1;
        if self.depth > self.max_depth {
            return Err(depth_error().into());
        }
        Ok(())
    }

    pub(crate) fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn finish(&mut self) -> Result<Text> {
        let text = std::mem::replace(&mut self.out, Out::new(None, 0)).finish();
        self.check_deadline()?;
        let text = text.ok_or_else(output_limit_error)?;
        Ok(text.into_text())
    }

    pub(crate) fn tape(&mut self, write: &mut dyn FnMut(&mut Self) -> Result<()>) -> Result<Tape> {
        let outer = self.out.begin();
        let result = write(self);
        let tape = self.out.end(outer);
        result.map(|()| tape)
    }

    /// Puts a blank line or a line break before the output of `write` when
    /// content came after `start`. Returns `true` when `write` wrote content.
    pub(crate) fn below(
        &mut self,
        start: Mark,
        blank: bool,
        write: &mut dyn FnMut(&mut Self) -> Result<()>,
    ) -> Result<bool> {
        let before = self.out.mark();
        let gap = self
            .out
            .wrote_since(start)
            .then(|| self.out.begin_gap(blank));
        write(self)?;
        if let Some(gap) = gap {
            self.out.end_gap(gap);
        }
        Ok(self.out.wrote_since(before))
    }

    /// Converts the metadata with this writer, without the variables.
    fn meta_context(
        &mut self,
        meta: &weavon_ast::Meta,
    ) -> weavon_core::Result<weavon_templates::Context> {
        let max_depth = self.max_depth;
        let writer = std::cell::RefCell::new(&mut *self);
        weavon_core::shared::meta_context::meta_to_context(
            meta,
            &weavon_templates::Context::new(),
            max_depth,
            &mut |blocks| {
                let mut w = writer.write_ref();
                w.tape(&mut |w| match w.opts.reference_location {
                    ReferenceLocation::EndOfDocument => w.write_blocks(blocks),
                    _ => w.write_with_notes(blocks, &[], true),
                })
                .map(|tape| tape_to_doc(&tape))
                .map_err(Into::into)
            },
            &mut |inlines| {
                writer
                    .write_ref()
                    .inline_list(inlines, false)
                    .map_err(Into::into)
            },
        )
    }

    /// `lead` puts a blank line before notes that come first.
    fn write_with_notes(
        &mut self,
        blocks: &[Block],
        outer: &[(usize, &[Block])],
        lead: bool,
    ) -> Result<()> {
        let location = self.opts.reference_location;
        self.enter()?;
        let start = self.out.mark();
        for (index, block) in blocks.iter().enumerate() {
            self.step()?;
            if location == ReferenceLocation::EndOfSection
                && !self.in_section_flush
                && matches!(block, Block::Header(..))
            {
                self.in_section_flush = true;
                let gap = (lead || self.out.wrote_since(start)).then(|| self.out.begin_gap(true));
                let notes = self.out.mark();
                self.write_pending(outer)?;
                self.in_section_flush = false;
                if self.out.wrote_since(notes) {
                    self.out.blankline();
                } else if let Some(gap) = gap {
                    self.out.end_gap(gap);
                }
            }
            let previous = index.checked_sub(1).and_then(|i| blocks.get(i));
            self.block_with_spacing(previous, block, blocks.get(index + 1))?;
            if location == ReferenceLocation::EndOfBlock
                && self.below(start, true, &mut |w| w.write_pending(outer))?
            {
                self.out.blankline();
            }
        }
        self.leave();
        Ok(())
    }

    fn document(&mut self, blocks: &[Block]) -> Result<()> {
        let start = self.out.mark();
        if self.opts.reference_location == ReferenceLocation::EndOfDocument {
            self.write_blocks(blocks)?;
        } else {
            // With a table of contents, Pandoc starts the body with a blank
            // line before the notes of the first section.
            let lead = self.opts.table_of_contents && self.opts.template.is_some();
            self.write_with_notes(blocks, &[], lead)?;
        }
        self.below(start, true, &mut |w| w.write_pending(&[]))?;
        Ok(())
    }

    #[cfg(test)]
    fn document_doc(&mut self, blocks: &[Block]) -> Result<weavon_layout::Doc> {
        self.tape(&mut |w| w.document(blocks))
            .map(|tape| tape_to_doc(&tape))
    }

    /// Writes the notes and the link references that wait for output. An
    /// inner note takes its content from `outer`.
    fn write_pending(&mut self, outer: &[(usize, &[Block])]) -> Result<()> {
        let start = self.out.mark();
        let notes = std::mem::take(&mut self.notes);
        self.note_generation(start, outer, notes)?;
        let refs = std::mem::take(&mut self.refs);
        self.pending_targets.clear();
        self.pending_target_index.clear();
        if refs.is_empty() {
            return Ok(());
        }
        self.below(start, true, &mut |w| {
            w.out.open_nest(2);
            for (index, reference) in refs.iter().enumerate() {
                w.step()?;
                if index > 0 {
                    w.out.cr();
                }
                w.reference_line(reference);
            }
            w.out.close();
            if w.opts.template.is_some() {
                w.out.blankline();
            }
            Ok(())
        })?;
        Ok(())
    }

    /// Writes one generation of waiting notes, then the notes that they add.
    /// Pandoc numbers the inner notes after all notes of this generation. An
    /// inner note takes its content from `outer` without a copy.
    fn note_generation(
        &mut self,
        start: Mark,
        outer: &[(usize, &[Block])],
        notes: Vec<PendingNote>,
    ) -> Result<()> {
        if notes.is_empty() {
            return Ok(());
        }
        let mut items = Vec::with_capacity(notes.len());
        for PendingNote { body, state } in &notes {
            let blocks = match body {
                NoteBody::Owned(blocks) => blocks.as_slice(),
                NoteBody::Inner(key) => outer
                    .binary_search_by_key(key, |(key, _)| *key)
                    .ok()
                    .and_then(|index| outer.get(index))
                    .map(|(_, blocks)| *blocks)
                    .ok_or_else(|| Error::App(text_from("A waiting note is lost")))?,
            };
            items.push((blocks, state));
        }
        let mut inner = Vec::new();
        for (blocks, _) in &items {
            outer_notes(blocks, &mut inner);
        }
        inner.sort_cold_by_key(|(key, _)| *key);
        let next_keys = inner.iter().map(|(key, _)| *key).collect();
        let saved_keys = std::mem::replace(&mut self.note_keys, next_keys);
        for (blocks, state) in &items {
            self.below(start, true, &mut |w| w.note_item(&inner, blocks, state))?;
        }
        self.note_keys = saved_keys;
        let next = std::mem::take(&mut self.notes);
        self.note_generation(start, &inner, next)
    }

    fn note_item(
        &mut self,
        inner: &[(usize, &[Block])],
        blocks: &[Block],
        note: &NoteState,
    ) -> Result<()> {
        let depth = std::mem::replace(&mut self.depth, note.depth);
        let upper = std::mem::replace(&mut self.upper, note.upper);
        let breaks = std::mem::replace(&mut self.breaks_as_spaces, note.breaks_as_spaces);
        let starts_inline = matches!(blocks.first(), Some(Block::Para(_) | Block::Plain(_)));
        let footnote = self.has(Extension::Footnotes) || self.variant == Variant::Markua;
        let tab = run_length(self.opts.tab_stop);
        let prefix = &self.opts.identifier_prefix;
        let number = note.number;
        let (marker, room) = if footnote {
            (format!("[^{prefix}{number}]:"), tab)
        } else {
            (format!("[{prefix}{number}]"), tab.saturating_sub(2))
        };
        self.out.text(&marker);
        if starts_inline {
            let pad = room.saturating_sub(marker.chars().count()).max(1);
            self.out.text(&" ".repeat(pad));
        } else {
            self.out.cr();
        }
        if footnote {
            self.out.open_nest(tab);
        }
        if self.opts.reference_location == ReferenceLocation::EndOfSection && !self.in_section_flush
        {
            self.write_with_notes(blocks, inner, true)?;
        } else {
            self.write_blocks(blocks)?;
        }
        if footnote {
            self.out.close();
        }
        self.depth = depth;
        self.upper = upper;
        self.breaks_as_spaces = breaks;
        Ok(())
    }

    fn reference_line(&mut self, reference: &LinkRef) {
        let label = weavon_ast::join_text!("[", reference.label, "]:");
        // The destination goes to the next line only when the last line of the
        // label fills the line (the references have an indent of 2).
        let last_line = label.rsplit('\n').next().unwrap_or("");
        let full = line_width_for(self.opts, self.variant)
            .is_some_and(|width| 2 + weavon_layout::real_length(last_line) >= width);
        let url = url_text(&reference.target.url);
        let title = &reference.target.title;
        self.out.text(&label);
        if full {
            self.out.cr();
        } else if !url.is_empty() || !title.is_empty() {
            self.out.text(" ");
        }
        self.out.open_nest(2);
        self.out.text(&url);
        if !title.is_empty() {
            self.out.space();
            self.out.text(&weavon_ast::join_text!("\"", title, "\""));
        }
        self.out.close();
        if !reference.attr.is_empty() {
            self.out.space();
            self.write_attr(&reference.attr);
        }
    }
}

/// The longest run of one character that a size from the input or the
/// options can make (heading level, column width, tab stop). Larger values
/// are cut to this length, so that an absurd number cannot exhaust memory.
pub(crate) const MAX_RUN: usize = 100_000;

/// Converts a size from the input or the options to a run length.
pub(crate) fn run_length(value: i64) -> usize {
    usize::try_from(value).unwrap_or(0).min(MAX_RUN)
}

/// A list of blocks or of inlines in a document tree.
#[derive(Clone, Copy)]
enum Level<'t> {
    Blocks(&'t [Block]),
    Inlines(&'t [Inline]),
}

/// A part directly below a list: a list, a note with its content, the level
/// of a heading, or a hard line break.
enum Child<'t> {
    Level(Level<'t>),
    Note(&'t Inline, &'t [Block]),
    Heading(i64),
    LineBreak,
}

#[cfg(test)]
thread_local! {
    /// The number of lists that the walks of the notes visited on this thread.
    pub(crate) static NOTE_WALK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Gives each part directly below a list to `child`.
fn for_each_child<'t>(level: Level<'t>, child: &mut dyn FnMut(Child<'t>)) {
    match level {
        Level::Blocks(list) => {
            for block in list {
                match block {
                    Block::Plain(inlines) | Block::Para(inlines) => {
                        child(Child::Level(Level::Inlines(inlines)));
                    }
                    Block::Header(b) => {
                        let (level, _, inlines) = &**b;
                        child(Child::Heading(*level));
                        child(Child::Level(Level::Inlines(inlines)));
                    }
                    Block::LineBlock(lines) => {
                        for line in lines {
                            child(Child::Level(Level::Inlines(line)));
                        }
                    }
                    Block::BlockQuote(inner) => {
                        child(Child::Level(Level::Blocks(inner)));
                    }
                    Block::Div(b) => {
                        let (_, inner) = &**b;
                        child(Child::Level(Level::Blocks(inner)));
                    }
                    Block::BulletList(items) => {
                        for item in items {
                            child(Child::Level(Level::Blocks(item)));
                        }
                    }
                    Block::OrderedList(b) => {
                        let (_, items) = &**b;
                        for item in items {
                            child(Child::Level(Level::Blocks(item)));
                        }
                    }
                    Block::DefinitionList(items) => {
                        for (term, definitions) in items {
                            child(Child::Level(Level::Inlines(term)));
                            for definition in definitions {
                                child(Child::Level(Level::Blocks(definition)));
                            }
                        }
                    }
                    Block::Figure(b) => {
                        let (_, caption, inner) = &**b;
                        child(Child::Level(Level::Blocks(&caption.long)));
                        if let Some(short) = &caption.short {
                            child(Child::Level(Level::Inlines(short)));
                        }
                        child(Child::Level(Level::Blocks(inner)));
                    }
                    Block::Table(table) => {
                        child(Child::Level(Level::Blocks(&table.caption.long)));
                        if let Some(short) = &table.caption.short {
                            child(Child::Level(Level::Inlines(short)));
                        }
                        let rows = table
                            .head
                            .rows
                            .iter()
                            .chain(
                                table
                                    .bodies
                                    .iter()
                                    .flat_map(|b| b.head.iter().chain(&b.body)),
                            )
                            .chain(&table.foot.rows);
                        for cell in rows.flat_map(|row| &row.cells) {
                            child(Child::Level(Level::Blocks(&cell.content)));
                        }
                    }
                    Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
                }
            }
        }
        Level::Inlines(list) => {
            for inline in list {
                match inline {
                    Inline::Emph(inner)
                    | Inline::Underline(inner)
                    | Inline::Strong(inner)
                    | Inline::Strikeout(inner)
                    | Inline::Superscript(inner)
                    | Inline::Subscript(inner)
                    | Inline::SmallCaps(inner)
                    | Inline::Quoted(_, inner) => child(Child::Level(Level::Inlines(inner))),
                    Inline::Span(b) => {
                        let (_, inner) = &**b;
                        child(Child::Level(Level::Inlines(inner)))
                    }
                    Inline::Link(b) | Inline::Image(b) => {
                        let (_, inner, _) = &**b;
                        child(Child::Level(Level::Inlines(inner)))
                    }
                    Inline::Cite(b) => {
                        let (citations, inner) = &**b;
                        child(Child::Level(Level::Inlines(inner)));
                        for citation in citations {
                            child(Child::Level(Level::Inlines(&citation.prefix)));
                            child(Child::Level(Level::Inlines(&citation.suffix)));
                        }
                    }
                    Inline::Note(inner) => child(Child::Note(inline, inner)),
                    Inline::LineBreak => child(Child::LineBreak),
                    Inline::Str(_)
                    | Inline::Space
                    | Inline::SoftBreak
                    | Inline::Code(..)
                    | Inline::Math(..)
                    | Inline::RawInline(..) => {}
                }
            }
        }
    }
}

/// Returns `true` when the blocks hold more than `limit` levels of nested
/// lists. The walk uses no recursion, so that a deep tree cannot overflow
/// the stack before the writer copies it.
pub(crate) fn deeper_than(blocks: &[Block], limit: usize) -> bool {
    let mut stack = vec![(Level::Blocks(blocks), 1)];
    while let Some((level, depth)) = stack.pop() {
        if depth > limit {
            return true;
        }
        #[cfg(test)]
        NOTE_WALK.with(|count| count.set(count.get() + 1));
        for_each_child(level, &mut |child| match child {
            Child::Level(list) => stack.push((list, depth + 1)),
            Child::Note(_, inner) => stack.push((Level::Blocks(inner), depth + 1)),
            Child::Heading(_) | Child::LineBreak => {}
        });
    }
    false
}

/// Adds the notes in the blocks that no other note holds, by the
/// address of the note element, with their content. The walk uses no
/// recursion and does not go into the notes.
fn outer_notes<'b>(blocks: &'b [Block], notes: &mut Vec<(usize, &'b [Block])>) {
    let mut stack = vec![Level::Blocks(blocks)];
    while let Some(level) = stack.pop() {
        #[cfg(test)]
        NOTE_WALK.with(|count| count.set(count.get() + 1));
        for_each_child(level, &mut |child| match child {
            Child::Level(list) => stack.push(list),
            Child::Note(note, inner) => notes.push((note_key(note), inner)),
            Child::Heading(_) | Child::LineBreak => {}
        });
    }
}

/// Returns the lowest heading level in `blocks`, and `true` when they hold a
/// hard line break. The walk goes into the notes and uses no recursion.
pub(crate) fn headings_and_breaks(blocks: &[Block]) -> (Option<i64>, bool) {
    let mut lowest: Option<i64> = None;
    let mut breaks = false;
    let mut stack = vec![Level::Blocks(blocks)];
    while let Some(level) = stack.pop() {
        for_each_child(level, &mut |child| match child {
            Child::Level(list) => stack.push(list),
            Child::Note(_, inner) => stack.push(Level::Blocks(inner)),
            Child::Heading(level) => lowest = Some(lowest.map_or(level, |l| l.min(level))),
            Child::LineBreak => breaks = true,
        });
    }
    (lowest, breaks)
}

/// The key of a note element in [`W::note_keys`]: its address.
pub(crate) fn note_key(note: &Inline) -> usize {
    std::ptr::from_ref(note).addr()
}

/// The error for a document that is deeper than the nesting limit.
pub(crate) fn depth_error() -> Error {
    Error::App(text_from(
        "The document is nested too deeply for the Markdown writer",
    ))
}

pub(crate) fn output_limit_error() -> Error {
    Error::App(text_from("The document exceeds the output limit."))
}

/// The error for a table with more grid positions than the table-cell limit.
pub(crate) fn table_size_error() -> Error {
    Error::App(text_from(
        "A table has more cells than the Markdown writer allows",
    ))
}

/// Writes a URL for a link destination.
pub(crate) fn url_text(url: &str) -> std::borrow::Cow<'_, str> {
    if url.contains(crate::inlines::is_haskell_space) {
        weavon_ast::join_text!("<", url, ">").into()
    } else {
        url.into()
    }
}
