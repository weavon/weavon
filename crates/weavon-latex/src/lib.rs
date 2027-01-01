//! The LaTeX and Beamer writers of Weavon.
//!
//! The writer streams layout events directly into [`weavon_layout::Sink`],
//! rendering at the line width of the options without building an intermediate
//! document rope, as Pandoc does. With a template in the options, the writer
//! lays out the first blocks of the body live when it can. It records the
//! other blocks into a [`weavon_layout::Tape`] and renders the template with
//! the context of `standalone.rs`.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]

use weavon_core::shared::IntoText as _;

macro_rules! record {
    ($w:expr, $body:expr) => {{
        $w.out.begin();
        let res = $body;
        $w.finish_record(res)
    }};
}

macro_rules! vsep_item {
    ($w:expr, $wrote:expr, $body:expr) => {{
        let guard = $w.begin_vsep(*$wrote);
        let res = $body;
        $w.end_vsep($wrote, guard, res.is_ok());
        res
    }};
}

mod beamer;
mod blocks;
mod highlight;
mod inlines;
mod lang;
#[cfg(test)]
mod option_tests;
mod parallel;
pub mod shared;
mod sink;
mod standalone;
mod table;
#[cfg(test)]
mod wave9_tests;

use std::cell::OnceCell;
use std::sync::Arc;

use weavon_ast::{Block, Inline, Pandoc, Text};
use weavon_core::{
    CiteMethod, Context, Diagnostic, Error, Extension, FormatId, LogMessage, MediaBag,
    TemplateWriter, TopLevelDivision, WrapOption, Writer, WriterOptions,
};
use weavon_layout::sink::TapeEvent;
use weavon_layout::{Tape, doc_to_tape};
use weavon_templates::Template;

use crate::inlines::LocatorLabels;
use crate::sink::LatexSink;

use weavon_latex_core::escape;

type Result<T> = std::result::Result<T, weavon_core::error::BoxError>;

pub use escape::{StringContext, escape_uri, string_to_latex, to_label};

/// Returns the writer for `latex` or `beamer`.
pub fn writer(format: &str) -> Option<Writer> {
    match FormatId::from_name(format) {
        Some(FormatId::Latex) => Some(Writer::Text(Arc::new(TemplateWriter(write_latex)))),
        Some(FormatId::Beamer) => Some(Writer::Text(Arc::new(TemplateWriter(write_beamer)))),
        _ => None,
    }
}

/// Renders a document as LaTeX: a fragment, or the template of the options.
pub fn write_latex(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> weavon_core::Result<Text> {
    Ok(write(doc, options, context, false)?)
}

/// Returns the inline layout for `-t latex`.
///
/// BibTeX and BibLaTeX writers can indent continuation lines by four spaces
/// before they render the layout.
pub fn inlines_to_doc(
    inlines: &[Inline],
    options: &WriterOptions,
    context: &mut Context,
) -> weavon_core::Result<weavon_layout::Doc> {
    let mut writer = LatexWriter::new(options, context.limits.max_nesting_depth, false)?;
    writer.native = context.compat_mode().is_native();
    if writer.native {
        writer.media = Some(std::mem::take(&mut context.media));
    }
    let result = writer.write_inlines(inlines);
    if let Some(media) = writer.media.take() {
        context.media = media;
    }
    let doc = result.map(|()| {
        let out = std::mem::replace(&mut writer.out, LatexSink::recorder());
        weavon_layout::tape_to_doc(&out.into_tape())
    });
    for warning in writer.warnings {
        context.report(warning);
    }
    for diagnostic in writer.diagnostics {
        context.emit_diagnostic(diagnostic);
    }
    Ok(doc?)
}

/// Renders a document as Beamer slides: a fragment, or the template of the options.
pub fn write_beamer(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> weavon_core::Result<Text> {
    Ok(write(doc, options, context, true)?)
}

fn write(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
    beamer: bool,
) -> Result<Text> {
    // The digest needs the body with no line wrapping. A second run loses the
    // image warnings when the first run added images to the bag. The live
    // layout cannot stop for a deadline or a cancel token.
    let live = options.template.is_some()
        && context.layout_stop().is_none()
        && context.media.is_empty()
        && context.source_date_epoch().is_none()
        && context
            .host()
            .environment_variable("SOURCE_DATE_EPOCH")
            .is_none();
    if live && let Some(text) = write_document(doc, options, context, beamer, true)? {
        return Ok(text);
    }
    Ok(write_document(doc, options, context, beamer, false)?.unwrap_or_default())
}

/// Writes the document. Returns `None` when `live` is `true` and
/// [`LatexWriter::write_live`] or [`render_after_newline`] refuses the body.
fn write_document(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
    beamer: bool,
    live: bool,
) -> Result<Option<Text>> {
    let max_depth = context.limits.max_nesting_depth;
    // The class lookup below reads the variables, also for a fragment.
    standalone::check_variable_depth(&options.variables, max_depth)?;
    let mut writer = LatexWriter::new(options, max_depth, beamer)?;
    if options.cite_method == CiteMethod::Biblatex
        && let Some(lang) = doc
            .meta
            .get("lang")
            .map(weavon_core::shared::stringify_meta)
    {
        if weavon_citeproc::parse_lang(&lang).is_err() {
            writer.warnings.push(LogMessage::InvalidLang(lang));
        } else {
            writer.citation_lang = Some(lang.into_string());
        }
    }
    if options.variables.get("csquotes").is_none() {
        writer.csquotes = doc.meta.get("csquotes").is_some();
    }
    writer.chapter_class = standalone::has_chapters(
        standalone::document_class(&doc.meta, &options.variables).as_deref(),
    );
    writer.native = context.compat_mode().is_native();
    if writer.native {
        writer.media = Some(std::mem::take(&mut context.media));
    }
    let width = match options.wrap_text {
        WrapOption::WrapAuto => usize::try_from(options.columns).ok(),
        WrapOption::WrapNone | WrapOption::WrapPreserve => None,
    };
    let body_result = (|| -> Result<Option<weavon_templates::Context>> {
        // Pandoc converts the metadata before the body.
        let fields = match options.template {
            Some(_) => Some(writer.meta_context(&doc.meta)?),
            None => None,
        };
        writer.out = if options.template.is_some() || cfg!(test) {
            LatexSink::recorder()
        } else {
            LatexSink::new(width, usize::MAX)
        };
        writer.language_sections = !beamer;
        let blocks = body_blocks(&doc.blocks, options.cite_method);
        let write = |writer: &mut LatexWriter<'_>, wrote: &mut bool, blocks: &[&Block]| {
            writer.out.reserve(blocks.len().saturating_mul(192));
            if beamer {
                writer.write_slides(blocks)
            } else {
                writer.write_blocks_after(wrote, BlockSlice::Refs(blocks))
            }
        };
        let (start, limit) = match options.template {
            Some(_) if live => (live_blocks(&blocks, beamer), output_limit(context)),
            Some(_) => (0, 0),
            None => (live_blocks(&blocks, beamer), usize::MAX),
        };
        let (start, rest) = blocks.split_at(start);
        let mut wrote = false;
        if writer.write_parallel(width, limit, start) {
            wrote = true;
        } else if !live || start.is_empty() {
            write(&mut writer, &mut wrote, &blocks)?;
            return Ok(fields);
        } else if !writer.write_live(width, limit, |writer| write(writer, &mut wrote, start))? {
            return Ok(fields);
        }
        if !rest.is_empty() {
            write(&mut writer, &mut wrote, rest)?;
        }
        Ok(fields)
    })();
    if let Some(media) = writer.media.take() {
        context.media = media;
    }
    let mut fields = body_result?;
    let out = std::mem::replace(&mut writer.out, LatexSink::recorder());
    let text = match (&options.template, fields.as_mut()) {
        (Some(template), Some(fields)) => {
            let body = out.into_tape();
            writer.add_writer_fields(fields, doc, &body, context)?;
            let fields = std::mem::take(fields);
            if live {
                match render_after_newline(context, template, fields, body, width)? {
                    Some(text) => text,
                    None => return Ok(None),
                }
            } else {
                context.render_template_body(template, fields, body, width)?
            }
        }
        _ => finish_fragment(out, width),
    };
    for warning in writer.warnings {
        context.report(warning);
    }
    for diagnostic in writer.diagnostics {
        context.emit_diagnostic(diagnostic);
    }
    Ok(Some(text.into_text()))
}

fn output_limit(context: &Context) -> usize {
    usize::try_from(context.limits.max_output_size).unwrap_or(usize::MAX)
}

/// Renders a template around a body that is already laid out. Returns `None`
/// when the body is empty, when `fields` sets it, or when the template does
/// not write it one time, unchanged and on lines of its own. A text next to
/// the body can move the last word of the body to a new line.
fn render_after_newline(
    context: &Context,
    template: &Template,
    mut fields: weavon_templates::Context,
    mut body: Tape,
    width: Option<usize>,
) -> Result<Option<String>> {
    if fields.get("body").is_some() {
        return Ok(None);
    }
    let limit = output_limit(context);
    let around = template.render_around_until(&mut fields, "body", limit.saturating_mul(4), || {
        context.check_deadline().is_err()
    });
    context.check_deadline()?;
    let Some((mut tape, after)) = around
        .and_then(|(before, after)| {
            Some((
                doc_to_tape(before.as_layout())?,
                doc_to_tape(after.as_layout())?,
            ))
        })
        .filter(|_| !body.is_empty())
    else {
        return Ok(None);
    };
    let mut newline_before = false;
    tape.for_each_event(|event| newline_before = matches!(event, TapeEvent::NewLine));
    let mut newline_after = None;
    after.for_each_event(|event| {
        newline_after.get_or_insert(matches!(event, TapeEvent::NewLine));
    });
    if !newline_before || newline_after == Some(false) {
        return Ok(None);
    }
    body.remove_final_newline();
    tape.append(&body);
    tape.append(&after);
    let text = tape.render_limited_with_stop(width, limit, context.layout_stop());
    context.check_deadline()?;
    text.map(Some).ok_or_else(|| {
        Error::App(weavon_core::shared::text_from(
            "The template exceeds the output limit.",
        ))
        .into()
    })
}

/// The number of blocks at the start of a body to lay out before the rest.
/// Code and raw text can end in a line break, and [`LatexWriter::write_live`]
/// needs an end in text.
fn live_blocks(blocks: &[&Block], beamer: bool) -> usize {
    // The slide level and the sections depend on all blocks.
    if beamer {
        return blocks.len();
    }
    // A heading with a language can hold the blocks after it.
    if !blocks.last().is_some_and(|block| ends_in_text(block))
        && blocks
            .iter()
            .any(|block| parallel::holds_next_blocks(block))
    {
        return 0;
    }
    blocks
        .iter()
        .rposition(|block| ends_in_text(block))
        .map_or(0, |last| last + 1)
}

/// `false` for a block whose output can end in a line break.
fn ends_in_text(mut block: &Block) -> bool {
    while let Block::Div(b) = block
        && let Some(last) = b.1.last()
    {
        block = last;
    }
    !matches!(block, Block::CodeBlock(..) | Block::RawBlock(..))
}

fn finish_fragment(out: LatexSink, width: Option<usize>) -> String {
    if out.is_recorder() {
        let tape = out.into_tape();
        let text = tape.render(width);
        #[cfg(test)]
        check_layout(&tape, &text, width);
        text
    } else {
        out.finish().unwrap_or_default()
    }
}

/// The differential check of the test builds: the live sink, the replay of
/// the tape and the document of `weavon_layout` give the same text.
#[cfg(test)]
fn check_layout(tape: &Tape, text: &str, width: Option<usize>) {
    let mut live = weavon_layout::Sink::new(width, usize::MAX);
    live.append(tape);
    assert_eq!(
        live.finish().as_deref(),
        Some(text),
        "the live layout differs"
    );
    assert_eq!(
        weavon_layout::tape_to_doc(tape).render(width),
        text,
        "the streaming layout differs from the layout of the document"
    );
}

/// The top-level blocks that the writer renders. With `natbib` or
/// `biblatex` the template places the bibliography: a top-level `refs` div
/// goes away, and so does a last level 1 heading, which titles the
/// bibliography.
fn body_blocks(blocks: &[Block], cite_method: CiteMethod) -> Vec<&Block> {
    let mut kept: Vec<&Block> = blocks.iter().collect();
    if cite_method == CiteMethod::Citeproc {
        return kept;
    }
    kept.retain(|block| !matches!(block, Block::Div(b) if b.0.id == "refs"));
    if matches!(kept.last(), Some(Block::Header(b)) if b.0 == 1) {
        kept.pop();
    }
    kept
}

/// The error for a document that is nested deeper than the limit.
pub(crate) fn too_deep() -> weavon_core::error::BoxError {
    Error::Parse(weavon_core::shared::text_from(
        "the document is nested too deeply for the LaTeX writer",
    ))
    .into()
}

#[derive(Clone, Copy)]
pub(crate) enum BlockSlice<'b> {
    Direct(&'b [Block]),
    Refs(&'b [&'b Block]),
}

impl<'b> BlockSlice<'b> {
    pub(crate) fn get(self, index: usize) -> Option<&'b Block> {
        match self {
            Self::Direct(s) => s.get(index),
            Self::Refs(s) => s.get(index).copied(),
        }
    }

    pub(crate) fn slice(self, range: std::ops::Range<usize>) -> Self {
        match self {
            Self::Direct(s) => Self::Direct(s.get(range).unwrap_or_default()),
            Self::Refs(s) => Self::Refs(s.get(range).unwrap_or_default()),
        }
    }
}

pub(crate) enum VsepGuard {
    First(weavon_layout::sink::Mark),
    Sep(weavon_latex_core::sink::DeferredSep),
}

/// Stands for the text before the lines of [`LatexWriter::lay_out`], which
/// ends in a newline.
const BEFORE: &str = "x\n";

/// The state of one run of the writer.
pub(crate) struct LatexWriter<'a> {
    pub(crate) options: &'a WriterOptions,
    pub(crate) beamer: bool,
    pub(crate) smart: bool,
    pub(crate) csquotes: bool,
    /// The current output sink, which lays out or records.
    pub(crate) out: LatexSink,
    /// Reusable scratch buffer for escaping text without per-word heap allocations.
    pub(crate) escape_buf: String,
    /// Reusable scratch buffer for highlighted code blocks and inline code.
    pub(crate) highlight_buf: String,
    /// Whether the current `highlight_buf` contains only printable ASCII and `'\n'`.
    pub(crate) highlight_ascii: bool,
    /// Single-class cache for embedded syntax lookups (`class -> syntax`).
    pub(crate) last_embedded_syntax: Option<(Text, Option<&'static weavon_highlight::Syntax>)>,
    /// The language of the BibLaTeX locator labels.
    citation_lang: Option<String>,
    /// The BibLaTeX locator labels, from the first citation that needs them.
    locator_labels: OnceCell<LocatorLabels>,
    pub(crate) max_depth: usize,
    pub(crate) depth: usize,
    /// `true` when the writer skips notes, for a short caption.
    pub(crate) skip_notes: bool,
    pub(crate) pending_notes: Vec<(usize, Tape)>,
    /// `true` inside a footnote.
    pub(crate) in_note: bool,
    /// `true` in a footnote until the end of a footnote in it. Code needs the
    /// environment of `fancyvrb` there.
    pub(crate) verbatim_note: bool,
    /// `true` inside a table or a minipage, where footnotes become marks.
    pub(crate) in_minipage: bool,
    /// `true` in the blocks of a figure, where a figure has no float.
    pub(crate) in_figure_body: bool,
    /// `true` directly inside the div with the identifier `refs`.
    pub(crate) in_references: bool,
    /// `true` in a cell of a table with no widths, where a line break gives
    /// a box of lines.
    pub(crate) box_lines: bool,
    pub(crate) links_as_spans: bool,
    /// `true` inside a `minipage` environment of a table cell.
    pub(crate) in_minipage_env: bool,
    /// `true` inside a table cell, where display math is inline math.
    pub(crate) in_cell: bool,
    /// `true` when the document class has chapters, which makes the
    /// default top-level division the chapter.
    pub(crate) chapter_class: bool,
    /// The slide level of a Beamer document.
    pub(crate) slide_level: i64,
    /// `true` in the first block of the first definition of a definition
    /// list, where each list follows `\\hfill`.
    pub(crate) in_definition: bool,
    /// `true` inside a command of the `soul` package.
    pub(crate) in_soul: bool,
    /// The children of an emphasis command that no note splits, by address.
    /// The search for a note then runs once for a chain of nested commands.
    pub(crate) unsplit: std::ops::Range<*const Inline>,
    /// `true` inside a heading.
    pub(crate) in_heading: bool,
    /// `true` inside the term of a definition list.
    pub(crate) in_term: bool,
    /// `true` inside a caption, where `\texttt` needs `\protect`.
    pub(crate) in_caption: bool,
    /// `true` inside the text of a citation of the citation filter, where a
    /// link to a bibliography entry is `\citeproc`.
    pub(crate) in_cite: bool,
    /// `true` inside a block quote.
    pub(crate) in_quote: bool,
    pub(crate) language_sections: bool,
    /// `true` at the start of a line, for `\strut` before a line break.
    pub(crate) empty_line: bool,
    /// The nesting level of ordered lists.
    pub(crate) enum_level: usize,
    /// `true` when lists show one item at a time (Beamer).
    pub(crate) incremental: bool,
    /// Counter for unique `\pandocfootnotemark{n}` / `\pandocfootnotetext{n}` IDs.
    pub(crate) next_note_id: usize,
    /// The syntax definitions when the options add files to the embedded
    /// definitions.
    pub(crate) registry: Option<weavon_highlight::Registry>,
    /// Reusable tokenizer session for the embedded syntax registry.
    pub(crate) highlight_session: Option<weavon_highlight::SliceSession<'static>>,
    /// The features that the output uses, for the template variables.
    pub(crate) usage: standalone::Usage,
    /// The warnings of the conversion, in order.
    pub(crate) warnings: Vec<LogMessage>,
    /// `true` when running in native mode (enables SVG-to-PNG MediaBag rasterization).
    pub(crate) native: bool,
    /// Borrowed/swapped document media bag during native LaTeX emission.
    pub(crate) media: Option<MediaBag>,
    /// Native structured diagnostics collected during writing.
    pub(crate) diagnostics: Vec<Diagnostic>,
}

impl<'a> LatexWriter<'a> {
    fn new(options: &'a WriterOptions, max_depth: usize, beamer: bool) -> Result<Self> {
        Ok(LatexWriter {
            options,
            beamer,
            smart: options.extensions.contains(Extension::Smart),
            csquotes: options
                .variables
                .get("csquotes")
                .is_some_and(standalone::csquotes_enabled),
            out: LatexSink::recorder(),
            escape_buf: String::new(),
            highlight_buf: String::new(),
            highlight_ascii: false,
            last_embedded_syntax: None,
            citation_lang: None,
            locator_labels: OnceCell::new(),
            max_depth,
            depth: 0,
            skip_notes: false,
            pending_notes: Vec::new(),
            in_note: false,
            verbatim_note: false,
            in_minipage: false,
            in_figure_body: false,
            in_references: false,
            box_lines: false,
            links_as_spans: false,
            in_minipage_env: false,
            in_cell: false,
            in_soul: false,
            unsplit: <[Inline]>::as_ptr_range(&[]),
            in_definition: false,
            chapter_class: false,
            slide_level: 0,
            in_heading: false,
            in_term: false,
            in_caption: false,
            in_cite: false,
            in_quote: false,
            language_sections: false,
            empty_line: true,
            enum_level: 0,
            incremental: options.incremental,
            next_note_id: 0,
            registry: weavon_highlight::load_registry(options)?,
            highlight_session: None,
            usage: standalone::Usage::default(),
            warnings: Vec::new(),
            native: false,
            media: None,
            diagnostics: Vec::new(),
        })
    }

    /// Lays out the output of `render` at once and sends the lines to
    /// `self.out`. Sends nothing and returns `false` when [`Self::lay_out`]
    /// refuses the output.
    fn write_live(
        &mut self,
        width: Option<usize>,
        limit: usize,
        render: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<bool> {
        let text = self.lay_out(width, limit, render)?;
        if let Some(text) = &text {
            self.write_lines(text);
        }
        Ok(text.is_some())
    }

    /// Returns [`BEFORE`] and the lines of the output of `render`, or `None`
    /// when the output does not start and end in text or needs more than
    /// `limit` bytes. A template joins a line break at each end of a body with its own line
    /// breaks.
    fn lay_out(
        &mut self,
        width: Option<usize>,
        limit: usize,
        render: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<Option<String>> {
        // The layout drops a final break. A text after the break keeps it.
        const END: &str = "\0";
        let outer = std::mem::replace(&mut self.out, LatexSink::new(width, limit));
        self.out.text(BEFORE);
        render(self)?;
        self.out.text_sized(END, 0);
        let text = std::mem::replace(&mut self.out, outer).finish();
        Ok(text.and_then(|mut text| {
            text.truncate(text.strip_suffix(END)?.len());
            let lines = text.strip_prefix(BEFORE)?;
            let refused =
                lines.is_empty() || lines.starts_with('\n') || lines.ends_with(['\n', ' ']);
            (!refused).then_some(text)
        }))
    }

    /// Sends the lines of [`Self::lay_out`] to `self.out`.
    fn write_lines(&mut self, text: &str) {
        let mut last = text.strip_prefix(BEFORE).unwrap_or(text);
        if let Some((finished, rest)) = last.rsplit_once('\n') {
            // The text holds newlines, which `text_sized` does not expect. The
            // newline after it resets the column, so its width has no effect.
            self.out.text_sized(finished, 0);
            self.out.newline();
            last = rest;
        }
        self.out.text(last);
    }

    #[inline(never)]
    pub(crate) fn finish_record(&mut self, result: Result<()>) -> Result<Tape> {
        let tape = self.out.end();
        match result {
            Ok(()) => Ok(tape),
            Err(err) => {
                self.out.recycle(tape);
                Err(err)
            }
        }
    }

    #[inline(never)]
    pub(crate) fn begin_vsep(&mut self, wrote: bool) -> VsepGuard {
        if wrote {
            VsepGuard::Sep(self.out.defer_blankline())
        } else {
            VsepGuard::First(self.out.mark())
        }
    }

    #[inline(never)]
    pub(crate) fn end_vsep(&mut self, wrote: &mut bool, guard: VsepGuard, ok: bool) {
        match guard {
            VsepGuard::First(mark) => {
                if ok && self.out.wrote_since(mark) {
                    *wrote = true;
                }
            }
            VsepGuard::Sep(sep) => {
                self.out.end_deferred_sep(sep);
            }
        }
    }

    /// Replays `tape` into `self.out` and returns it to the sink pool.
    #[inline(never)]
    pub(crate) fn emit(&mut self, tape: Tape) {
        self.out.append(&tape);
        self.out.recycle(tape);
    }

    pub(crate) fn flush_pending_notes(&mut self) {
        if !self.pending_notes.is_empty() {
            self.out.cr();
            self.write_pending_notes();
        }
    }

    #[inline(never)]
    pub(crate) fn write_pending_notes(&mut self) {
        let notes = std::mem::take(&mut self.pending_notes);
        for (index, (id, note)) in notes.into_iter().enumerate() {
            if index > 0 {
                self.out.cr();
            }
            self.out
                .text_parts(&["\\pandocfootnotetext{", &weavon_data::usize_str(id), "}{"]);
            self.emit(note);
            self.out.text("}");
        }
    }

    /// Enters one nesting level. Fails when the document is too deep.
    pub(crate) fn enter(&mut self) -> Result<()> {
        self.enter_levels(1)
    }

    /// Enters `levels` nesting levels at one time, for an element that
    /// needs much stack space.
    pub(crate) fn enter_levels(&mut self, levels: usize) -> Result<()> {
        self.depth = self.depth.saturating_add(levels);
        if self.depth > self.max_depth {
            return Err(too_deep());
        }
        Ok(())
    }

    /// Leaves one nesting level.
    pub(crate) fn leave(&mut self) {
        self.leave_levels(1);
    }

    /// Leaves `levels` nesting levels.
    pub(crate) fn leave_levels(&mut self, levels: usize) {
        self.depth = self.depth.saturating_sub(levels);
    }

    pub(crate) fn escape(&self, context: StringContext, text: &str) -> String {
        escape::escape_string(context, text, self.smart, self.options.prefer_ascii)
    }

    /// Escapes `text` into the reusable scratch buffer and emits it to `self.out`.
    #[inline]
    pub(crate) fn write_escaped_text(&mut self, context: StringContext, text: &str) {
        self.escape_buf.clear();
        escape::escape_into(
            context,
            text,
            self.smart,
            self.options.prefer_ascii,
            &mut self.escape_buf,
        );
        if self.escape_buf.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
            self.out.text_sized(&self.escape_buf, self.escape_buf.len());
        } else {
            self.out.text(&self.escape_buf);
        }
    }

    pub(crate) fn top_level_offset(&self) -> i64 {
        match self.options.top_level_division {
            TopLevelDivision::TopLevelPart => -1,
            TopLevelDivision::TopLevelChapter if self.beamer => -1,
            TopLevelDivision::TopLevelChapter => 0,
            TopLevelDivision::TopLevelDefault if self.chapter_class && self.beamer => -1,
            TopLevelDivision::TopLevelDefault if self.chapter_class => 0,
            TopLevelDivision::TopLevelSection | TopLevelDivision::TopLevelDefault => 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use weavon_ast::{Block, Inline, Meta, Pandoc};
    use weavon_core::{Context, WriterOptions};

    #[test]
    fn deeply_nested_inline_commands_stream_linearly() {
        const DEPTH: usize = 64;
        const WORDS: usize = 256;

        let mut payload = Vec::with_capacity(WORDS * 2);
        for i in 0..WORDS {
            if i > 0 {
                payload.push(Inline::Space);
            }
            payload.push(Inline::Str(format!("w{i}").into()));
        }

        let mut nested = payload;
        let mut expected_open = String::new();
        for level in 0..DEPTH {
            if level % 2 == 0 {
                nested = vec![Inline::Emph(nested)];
                expected_open.insert_str(0, "\\emph{");
            } else {
                nested = vec![Inline::Strong(nested)];
                expected_open.insert_str(0, "\\textbf{");
            }
        }
        let expected_words: String = (0..WORDS)
            .map(|i| format!("w{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        let expected = format!("{expected_open}{expected_words}{}", "}".repeat(DEPTH));

        let doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::Para(nested)],
        };
        let mut options = WriterOptions::default();
        options.wrap_text = weavon_core::WrapOption::WrapNone;
        let mut ctx = Context::pure();

        let rendered = crate::write_latex(&doc, &options, &mut ctx).expect("write_latex");
        assert_eq!(rendered, expected);
    }

    #[test]
    fn native_mode_rasterizes_media_bag_svg_to_companion_png_and_compat_keeps_includesvg() {
        use weavon_ast::{Attr, Target};
        use weavon_core::{CompatMode, MediaItem};

        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40" viewBox="0 0 80 40">
<defs><filter id="shadow"/></defs>
<rect x="2" y="2" width="76" height="36" fill="#16a34a" filter="url(#shadow)"/>
</svg>"##;
        let doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::Para(vec![Inline::image(
                Attr::default(),
                vec![Inline::Str("Flowchart".into())],
                Target::new("media/diagram-1.svg", ""),
            )])],
        };
        let mut options = WriterOptions::default();
        options.wrap_text = weavon_core::WrapOption::WrapNone;

        // Native mode emits companion PNG in context.media and uses \includegraphics.
        let mut native_ctx = Context::pure();
        native_ctx.set_compat_mode(CompatMode::Native);
        native_ctx.media.insert(
            "media/diagram-1.svg",
            MediaItem {
                mime_type: "image/svg+xml".into(),
                contents: svg.to_vec(),
            },
        );
        let native_tex = crate::write_latex(&doc, &options, &mut native_ctx)
            .unwrap_or_default()
            .into_string();
        assert!(
            native_tex.contains(
                "\\includegraphics[keepaspectratio,alt={Flowchart}]{media/diagram-1.png}"
            ),
            "{native_tex}"
        );
        assert!(!native_tex.contains("\\includesvg"), "{native_tex}");
        let png = native_ctx
            .media
            .get("media/diagram-1.png")
            .unwrap_or_else(|| unreachable!("companion PNG missing from media bag"));
        assert_eq!(png.mime_type, "image/png");
        assert!(png.contents.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(
            native_ctx
                .diagnostics()
                .iter()
                .any(|d| d.code == "W_SVG_FEATURE_UNSUPPORTED"),
            "expected W_SVG_FEATURE_UNSUPPORTED diagnostic, got {:?}",
            native_ctx.diagnostics()
        );

        // Compat mode leaves MediaBag untouched and emits \includesvg as <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> does.
        let mut compat_ctx = Context::pure();
        compat_ctx.set_compat_mode(CompatMode::Pandoc);
        compat_ctx.media.insert(
            "media/diagram-1.svg",
            MediaItem {
                mime_type: "image/svg+xml".into(),
                contents: svg.to_vec(),
            },
        );
        let compat_tex = crate::write_latex(&doc, &options, &mut compat_ctx)
            .unwrap_or_default()
            .into_string();
        assert!(
            compat_tex.contains("\\includesvg[keepaspectratio]{media/diagram-1.svg}"),
            "{compat_tex}"
        );
        assert!(compat_ctx.media.get("media/diagram-1.png").is_none());
        assert!(compat_ctx.diagnostics().is_empty());
    }

    #[test]
    fn simple_table_fast_path_respects_empty_paragraphs_and_empty_str() {
        use weavon_ast::{
            Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Inline, Meta, Pandoc, Row,
            Table, TableBody, TableFoot, TableHead,
        };
        use weavon_core::{Context, Extension, WriterOptions};

        let table = Table {
            attr: Attr::default(),
            caption: Caption {
                short: None,
                long: vec![],
            },
            col_specs: vec![
                ColSpec {
                    align: Alignment::AlignLeft,
                    width: ColWidth::ColWidthDefault,
                },
                ColSpec {
                    align: Alignment::AlignLeft,
                    width: ColWidth::ColWidthDefault,
                },
            ]
            .into(),
            head: TableHead {
                attr: Attr::default(),
                rows: vec![],
            },
            bodies: vec![TableBody {
                attr: Attr::default(),
                row_head_columns: 0,
                head: vec![],
                body: vec![Row {
                    attr: Attr::default(),
                    cells: vec![
                        Cell {
                            attr: Attr::default(),
                            align: Alignment::AlignDefault,
                            row_span: 1,
                            col_span: 1,
                            content: vec![Block::Para(vec![Inline::Str("A".into())])],
                        },
                        Cell {
                            attr: Attr::default(),
                            align: Alignment::AlignDefault,
                            row_span: 1,
                            col_span: 1,
                            content: vec![Block::Para(vec![Inline::Str("".into())])],
                        },
                    ],
                }],
            }],
            foot: TableFoot {
                attr: Attr::default(),
                rows: vec![],
            },
        };
        let doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::Table(Box::new(table))],
        };
        let mut ctx = Context::pure();
        let tex = crate::write_latex(&doc, &WriterOptions::default(), &mut ctx)
            .unwrap_or_default()
            .into_string();
        assert!(tex.contains("A & \\\\"), "unexpected stray space: {tex}");
        assert!(!tex.contains("A &  \\\\"), "stray space in row: {tex}");

        let empty_para_table = Table {
            attr: Attr::default(),
            caption: Caption {
                short: None,
                long: vec![],
            },
            col_specs: vec![ColSpec {
                align: Alignment::AlignLeft,
                width: ColWidth::ColWidthDefault,
            }]
            .into(),
            head: TableHead {
                attr: Attr::default(),
                rows: vec![],
            },
            bodies: vec![TableBody {
                attr: Attr::default(),
                row_head_columns: 0,
                head: vec![],
                body: vec![Row {
                    attr: Attr::default(),
                    cells: vec![Cell {
                        attr: Attr::default(),
                        align: Alignment::AlignDefault,
                        row_span: 1,
                        col_span: 1,
                        content: vec![Block::Para(vec![])],
                    }],
                }],
            }],
            foot: TableFoot {
                attr: Attr::default(),
                rows: vec![],
            },
        };
        let empty_doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::Table(Box::new(empty_para_table))],
        };
        let mut opts = WriterOptions::default();
        opts.extensions.enable(Extension::EmptyParagraphs);
        let mut ctx = Context::pure();
        let tex = crate::write_latex(&empty_doc, &opts, &mut ctx)
            .unwrap_or_default()
            .into_string();
        assert!(tex.contains("\\hfill\\par \\\\"), "{tex}");
    }
}
