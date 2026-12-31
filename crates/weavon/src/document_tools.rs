//! The addresses of a document, and the JSON results of the document tools
//! `inspect`, `extract` and `check`.
//!
//! An address is `SOURCE#PART` (`docs/adr/0002-locators.md`). `bN` is a
//! top-level block, counted from 1. `pN` is a page of a PDF document or a
//! slide, and `pN/bM` is a block on it. `SHEET/CELL:CELL` is a cell range of
//! an XLSX or ODS document. `hNUMBER` is the section of a numbered heading or
//! clause. The MCP server (where `extract` is the tool `read`), the C ABI
//! and the WebAssembly module use this module, so each interface gives the
//! same addresses, text and revision.

use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::IntoText;
use weavon_scene::SceneContext as _;

use weavon_ast::json::JsonWriter;
use weavon_ast::source::{NodePath, SourceSpan};
use weavon_ast::walk::query_inlines;
use weavon_ast::{Block, Inline, Pandoc, SortCold as _, drop_deep};
use weavon_core::locator::{Locator, LocatorError, Part, parse_locator};
use weavon_core::revision::{AnalysisId, Revision, Sha256Digest};
use weavon_core::shared::block_kind_name;
use weavon_core::{
    CompatMode, Context, Diagnostic, Error, FormatId, Output, SourceMap, SourceRange, WriterOptions,
};
use weavon_scene::SceneDoc;

use crate::WEAVON_VERSION;
use crate::formats;
use crate::parts::{self, PartError, PartErrorKind, Pieces, sheets};
use crate::pipeline::read_bytes;
pub use crate::rag::upper_token_estimate;
use crate::rag::upper_token_estimate_with_check;
use crate::shield::{EnvelopeMeta, ShieldFinding, UntrustedEnvelope};

mod layout;
mod selection;
use self::layout::{
    Found, Layout, Pages, Places, ReadAgain, Workbook, get_or_read, places_of_equal_texts, read_ods,
};
pub use selection::{AnalysisInputs, Selected, TextSpan};

/// The source name of an input that has no name.
pub const UNNAMED_SOURCE: &str = "-";

/// The token limit of [`AddressedDocument::extract`] when the caller gives none.
pub const DEFAULT_TOKENS: usize = 4000;

/// Why [`AddressedDocument::extract`] failed.
#[derive(Debug)]
pub enum ExtractError {
    /// The address is not valid, names another source or names no part of
    /// the document. The text is the message for the caller.
    Address(String),
    /// Weavon could not write the text.
    Write(Error),
}

/// Structured reason an addressed document operation failed.
#[derive(Debug)]
#[non_exhaustive]
pub enum SelectionError {
    /// The address is not valid, names another source, or names no part.
    Address(String),
    /// The address matched more than one part or block.
    Ambiguous(String),
    /// Weavon could not read or write the document.
    Write(Error),
}

impl From<Error> for SelectionError {
    fn from(error: Error) -> Self {
        Self::Write(error)
    }
}

impl From<PartError> for SelectionError {
    fn from(error: PartError) -> Self {
        let (PartError::Address(text) | PartError::TooLarge(text)) = error;
        Self::Address(text)
    }
}

impl From<PartErrorKind> for SelectionError {
    fn from(error: PartErrorKind) -> Self {
        match error {
            PartErrorKind::Ambiguous(text) => Self::Ambiguous(text),
            PartErrorKind::Address(text) | PartErrorKind::TooLarge(text) => Self::Address(text),
        }
    }
}

impl From<SelectionError> for ExtractError {
    fn from(error: SelectionError) -> Self {
        match error {
            SelectionError::Address(text) | SelectionError::Ambiguous(text) => Self::Address(text),
            SelectionError::Write(error) => Self::Write(error),
        }
    }
}

impl From<ExtractError> for SelectionError {
    fn from(error: ExtractError) -> Self {
        match error {
            ExtractError::Address(text) => Self::Address(text),
            ExtractError::Write(error) => Self::Write(error),
        }
    }
}

impl From<Error> for ExtractError {
    fn from(error: Error) -> Self {
        ExtractError::Write(error)
    }
}

impl From<PartError> for ExtractError {
    fn from(error: PartError) -> Self {
        let (PartError::Address(text) | PartError::TooLarge(text)) = error;
        ExtractError::Address(text)
    }
}

/// A document in native mode with the source range of each top-level block.
pub struct AddressedDocument {
    revision: Revision,
    format: String,
    family: String,
    doc: Pandoc,
    text: Option<String>,
    ranges: Vec<Option<Range<usize>>>,
    sorted_starts: Vec<(usize, usize)>,
    places: Places,
    pieces: OnceLock<Pieces>,
    again: ReadAgain,
    cut_text: Vec<Diagnostic>,
}

impl Drop for AddressedDocument {
    fn drop(&mut self) {
        drop_deep(std::mem::take(&mut self.doc));
    }
}

impl AddressedDocument {
    /// Reads a document in native mode and records the source range of each
    /// top-level block. `source` is the source name of the addresses and the
    /// revision, or `None` for [`UNNAMED_SOURCE`]. With no `from`, the source
    /// name and the bytes give the format.
    ///
    /// # Errors
    ///
    /// The errors of [`read_bytes`].
    pub fn read(
        bytes: &[u8],
        source: Option<&str>,
        from: Option<&str>,
        main_content: bool,
        clean: bool,
        cx: &mut Context,
    ) -> Result<Self, Error> {
        let name = source.unwrap_or_default();
        let again = ReadAgain::new(cx);
        let format = match from {
            Some(from) => from.to_owned(),
            None if parts::is_ods_file(name) => "ods".to_owned(),
            None => formats::native_input_format(name, bytes)?.to_owned(),
        };
        let spec = formats::format_spec_with_mode(&format, CompatMode::Native);
        let family = spec.name.to_string();
        cx.span_table_mut().clear();
        cx.set_track_source_spans(true);
        let warned = cx.diagnostics().len();
        let (read, places) = if parts::is_ods_format(&family) {
            spec.extensions_with_mode(CompatMode::Native)?;
            let (read, workbook) = read_ods(bytes, cx)?;
            (read, Places::Sheets(OnceLock::from(workbook)))
        } else {
            let read = read_bytes(bytes, name, Some(&format), main_content, clean, cx)?;
            let places = match FormatId::from_name(&family) {
                Some(FormatId::Pdf) => Places::Pages(OnceLock::new()),
                Some(FormatId::Xlsx) => Places::Sheets(OnceLock::new()),
                _ => Places::Blocks(parts::block_parts(&family, &read.document.blocks)),
            };
            (read, places)
        };
        let reads_again = matches!(
            FormatId::from_name(&family),
            Some(FormatId::Pdf | FormatId::Xlsx | FormatId::Docx)
        );
        let count = read.document.blocks.len();
        let mut ranges = Vec::with_capacity(count);
        let mut sorted_starts = Vec::with_capacity(count);
        for index in 0..count {
            let path = u32::try_from(index).map(|index| NodePath::from_indices([index]));
            let range = path
                .ok()
                .and_then(|path| Some(cx.span_table().get(&path)?.range()));
            if let Some(range) = &range {
                sorted_starts.push((range.start, index));
            }
            ranges.push(range);
        }
        sorted_starts.sort_cold();
        let cut_text = parts::cut_text_warnings(cx.diagnostics().get(warned..).unwrap_or_default());
        Ok(AddressedDocument {
            revision: revision(source.unwrap_or(UNNAMED_SOURCE), bytes),
            format: format.to_lowercase(),
            family,
            doc: read.document,
            text: read.text,
            ranges,
            sorted_starts,
            places,
            pieces: OnceLock::new(),
            again: ReadAgain {
                bytes: if reads_again {
                    bytes.to_vec()
                } else {
                    Vec::new()
                },
                ..again
            },
            cut_text,
        })
    }

    /// The input format in lower case with its extension changes, for example
    /// `markdown` or `markdown+smart`.
    pub fn format(&self) -> &str {
        &self.format
    }

    /// The document tree.
    pub fn document(&self) -> &Pandoc {
        &self.doc
    }

    /// The decoded text of a text input, or `None` for a binary input.
    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    /// The source, the SHA-256 of the input bytes and the analysis id.
    pub fn revision(&self) -> &Revision {
        &self.revision
    }

    /// Returns the address of the top-level block at `index`, or `None` for a
    /// block with no address. A block of a PDF document has an address when
    /// the pages hold its text as often as the document does.
    pub fn address(&self, index: usize) -> Option<String> {
        let part = match &self.places {
            Places::Blocks(parts) => parts.get(index),
            _ => self.layout(&self.again.context()).ok()?.part(index),
        };
        self.locator(part?)
    }

    /// Returns the address of the last top-level block that has one. The result
    /// is `None` when no block has an address, or when the read of the parts
    /// fails, for example at the deadline of `cx`.
    pub fn last_address(&self, cx: &Context) -> Option<String> {
        let layout = self.layout(cx).ok()?;
        let mut blocks = (0..self.doc.blocks.len()).rev();
        blocks.find_map(|index| self.locator(layout.part(index)?))
    }

    fn locator(&self, part: &Part) -> Option<String> {
        let locator = Locator::new(self.revision.source_id.as_str(), part.clone()).ok()?;
        Some(locator.to_string())
    }

    /// Returns the index of the top-level block whose source range holds
    /// the byte `offset` of the decoded text.
    pub fn block_at(&self, offset: usize) -> Option<usize> {
        let after = self
            .sorted_starts
            .partition_point(|&(start, _)| start <= offset);
        let (_, index) = *self.sorted_starts.get(after.checked_sub(1)?)?;
        let range = self.ranges.get(index)?.as_ref()?;
        range.contains(&offset).then_some(index)
    }

    /// Finds a block in this revision. The address of a page, a section or a
    /// cell range names a block when it holds all of one block and no other.
    ///
    /// # Errors
    ///
    /// The address is invalid, names another file, or does not name one block
    /// of this document.
    pub fn resolve_block(&self, address: &str) -> Result<usize, ExtractError> {
        self.resolve_block_checked(address).map_err(Into::into)
    }

    /// Resolves `address` to one block index while keeping missing and
    /// ambiguous errors distinct.
    ///
    /// # Errors
    ///
    /// [`SelectionError::Ambiguous`] when `address` matches more than one block,
    /// [`SelectionError::Address`] when invalid or unmatched, or
    /// [`SelectionError::Write`] on a reader failure.
    #[inline(never)]
    pub fn resolve_block_checked(&self, address: &str) -> Result<usize, SelectionError> {
        let part = self.part(address)?;
        let cx = self.again.context();
        let found = self.find_checked(&part, &cx)?;
        let layout = self.layout(&cx)?;
        let blocks = match layout {
            Layout::Sheets(book) => {
                let table = book
                    .of_document
                    .iter()
                    .rposition(|of| of.as_ref() == Some(&part));
                Vec::from_iter(table)
            }
            _ => layout.blocks(&part, &found),
        };
        let (ambiguous, reason) = match *blocks {
            [block] if !matches!(found, Found::Clauses(..)) => return Ok(block),
            [_] => (false, "a part of one block"),
            [] => (false, "no whole block of the document"),
            _ => (true, "more than one block"),
        };
        let message = weavon_ast::join_text!(
            "the address `",
            address,
            "` names ",
            reason,
            "; give the address of one block that `inspect` lists"
        );
        Err(if ambiguous {
            SelectionError::Ambiguous(message)
        } else {
            SelectionError::Address(message)
        })
    }

    fn part(&self, address: &str) -> Result<Part, ExtractError> {
        let locator = locate(address)?;
        if address.contains('#') && Path::new(locator.path()) != Path::new(&self.revision.source_id)
        {
            return Err(ExtractError::Address(weavon_ast::join_text!(
                "the address `",
                address,
                "` names another file"
            )));
        }
        Ok(locator.part().clone())
    }

    fn layout(&self, cx: &Context) -> Result<Layout<'_>, Error> {
        let blocks = &self.doc.blocks;
        Ok(match &self.places {
            Places::Blocks(parts) => Layout::Blocks(parts),
            Places::Pages(pages) => Layout::Pages(get_or_read(pages, || {
                let (parts, page_blocks, _) = parts::pdf_blocks(&self.again.bytes, cx)?;
                Ok(Pages {
                    of_document: places_of_equal_texts(blocks, &parts, &page_blocks),
                    parts,
                    blocks: page_blocks,
                })
            })?),
            Places::Sheets(book) => Layout::Sheets(get_or_read(book, || {
                let sheets = sheets::read(&self.family, &self.again.bytes, cx)?;
                Ok(Workbook::new(sheets, blocks))
            })?),
        })
    }

    fn pieces(&self, cx: &Context) -> Result<&Pieces, Error> {
        get_or_read(&self.pieces, || {
            Ok(match self.layout(cx)? {
                Layout::Blocks(parts) => {
                    let scene = self.scene_with_numbers(cx)?;
                    Pieces::of_document(&self.doc, parts, scene.as_deref())
                }
                Layout::Pages(pages) => Pieces::of_blocks(&pages.blocks, &pages.parts),
                Layout::Sheets(_) => Pieces::of_blocks(&[], &[]),
            })
        })
    }

    fn scene_with_numbers(&self, cx: &Context) -> Result<Option<Arc<SceneDoc>>, Error> {
        let bytes = &self.again.bytes;
        if FormatId::from_name(&self.family) != Some(FormatId::Docx)
            || !parts::has_word_numbers(bytes, cx)?
        {
            return Ok(None);
        }
        let mut own = self.again.context();
        own.set_deadline(cx.deadline());
        own.set_cancel_token(cx.cancel_token().cloned());
        own.set_capture_scene(true);
        let read = read_bytes(bytes, "", Some(&self.format), false, false, &mut own)?;
        drop_deep(read.document);
        Ok(own.take_scene())
    }

    fn find(&self, part: &Part, cx: &Context) -> Result<Found, ExtractError> {
        self.find_checked(part, cx).map_err(Into::into)
    }

    #[inline(never)]
    fn find_checked(&self, part: &Part, cx: &Context) -> Result<Found, SelectionError> {
        let path = self.revision.source_id.as_str();
        parts::check_family(path, &self.family, part)?;
        let own = match (self.layout(cx)?, part) {
            (Layout::Blocks(_), Part::DocBlock { block }) => {
                let index = self.block_index(block.get())?;
                return Ok(Found::Blocks(index..index + 1));
            }
            (Layout::Sheets(book), Part::Range { range }) => {
                let max_empty = cx.limits.max_table_cells;
                let found = sheets::select(path, &book.sheets, range, max_empty)?;
                return Ok(Found::Cells(found.text));
            }
            (layout, _) => layout.parts(),
        };
        let position = |part| {
            own.iter()
                .position(|own| own == part)
                .ok_or_else(|| parts::no_part(path, part, None))
        };
        if let Part::Heading { .. } = part {
            let section = self.pieces(cx)?.select_checked(path, part)?;
            let (Some(first), Some(last)) = (section.texts.first(), section.texts.last()) else {
                return Err(parts::no_part(path, part, None).into());
            };
            let blocks = position(&first.part)?..position(&last.part)? + 1;
            if section.whole_parts {
                return Ok(Found::Blocks(blocks));
            }
            let texts: Vec<&str> = section
                .texts
                .iter()
                .map(|text| text.text.as_str())
                .collect();
            return Ok(Found::Clauses(blocks, texts.join("\n\n")));
        }
        let holds = |own: &Part| parts::holds(part, own);
        let start = own
            .iter()
            .position(holds)
            .ok_or_else(|| parts::no_part(path, part, own.first().zip(own.last())))?;
        let len = own.iter().skip(start).take_while(|own| holds(own)).count();
        Ok(Found::Blocks(start..start + len))
    }

    /// Returns the byte range of the block in the decoded source text, if known.
    pub fn block_range(&self, index: usize) -> Option<Range<usize>> {
        self.ranges.get(index)?.clone()
    }

    fn block_index(&self, block: u32) -> Result<usize, ExtractError> {
        let count = self.doc.blocks.len();
        match usize::try_from(block - 1) {
            Ok(index) if index < count => Ok(index),
            _ if count == 0 => Err(ExtractError::Address(
                "the document has no blocks".to_owned(),
            )),
            _ => Err(ExtractError::Address(weavon_ast::join_text!(
                "the document has no block b",
                block,
                "; its blocks are b1 to b",
                count
            ))),
        }
    }

    fn part_text(&self, part: &Part, cx: &mut Context) -> Result<String, ExtractError> {
        let found = match self.find(part, cx)? {
            Found::Blocks(found) => found,
            Found::Clauses(_, text) | Found::Cells(text) => return Ok(text),
        };
        let blocks = match self.layout(cx)? {
            Layout::Pages(pages) => &pages.blocks,
            _ => &self.doc.blocks,
        };
        let source = || {
            let start = self.block_range(found.start)?.start;
            let end = self.block_range(found.end - 1)?.end;
            self.text.as_deref()?.get(start..end)
        };
        if let Some(text) = source() {
            return Ok(text.to_owned());
        }
        let blocks = Pandoc {
            blocks: blocks[found].to_vec(),
            ..Pandoc::default()
        };
        let text = markdown(&blocks, cx);
        drop_deep(blocks);
        Ok(text?)
    }

    /// Returns the format, the metadata keys, the outline and the address of
    /// each top-level block, as a JSON object. A heading with a number
    /// that no other heading has also has `section`, the address of its section.
    pub fn inspect(&self) -> String {
        self.inspect_with_sources(&SourceMap::new(), None)
    }

    /// Lists all blocks or the selected zero-based block. Includes source locations when available.
    pub fn inspect_with_sources(&self, sources: &SourceMap, block: Option<usize>) -> String {
        let count = self.doc.blocks.len();
        let blocks = block.map_or(0..count, |i| i..i.saturating_add(1).min(count));
        self.inspect_json(sources, &Vec::from_iter(blocks), &self.again.context())
    }

    /// Lists the blocks that `address` names, or all blocks with no
    /// `address`. Includes source locations when available. A cell range names
    /// the header and the table of its sheet.
    ///
    /// # Errors
    ///
    /// [`ExtractError::Address`] for an address that names another source or
    /// no part of the document, and [`ExtractError::Write`] when the cancel
    /// token or the deadline of `cx` stops the read of the parts.
    pub fn inspect_part(
        &self,
        sources: &SourceMap,
        address: Option<&str>,
        cx: &Context,
    ) -> Result<String, ExtractError> {
        self.inspect_part_checked(sources, address, cx)
            .map_err(Into::into)
    }

    /// Lists the blocks that `address` names, keeping missing and ambiguous
    /// errors distinct.
    ///
    /// # Errors
    ///
    /// [`SelectionError::Ambiguous`], [`SelectionError::Address`], or
    /// [`SelectionError::Write`].
    pub fn inspect_part_checked(
        &self,
        sources: &SourceMap,
        address: Option<&str>,
        cx: &Context,
    ) -> Result<String, SelectionError> {
        let blocks = match address {
            Some(address) => {
                let part = self.part(address)?;
                let found = self.find_checked(&part, cx)?;
                self.layout(cx)?.blocks(&part, &found)
            }
            None => (0..self.doc.blocks.len()).collect(),
        };
        let json = self.inspect_json(sources, &blocks, cx);
        cx.check_deadline()?;
        Ok(json)
    }

    fn inspect_json(&self, sources: &SourceMap, blocks: &[usize], cx: &Context) -> String {
        let layout = self.layout(cx).ok();
        let part = |index| layout?.part(index);
        let is_header = |&index: &usize| matches!(self.doc.blocks[index], Block::Header(_));
        let pieces = blocks
            .iter()
            .any(is_header)
            .then(|| self.pieces(cx).ok())
            .flatten();
        let sections = pieces.map(Pieces::numbered_headings).unwrap_or_default();
        let sections: HashMap<&Part, Part> = sections.into_iter().collect();
        let place = |w: &mut JsonWriter, index: usize| {
            let address = part(index).and_then(|part| self.locator(part));
            address_field(w, address.as_deref());
            if let Some(span) = self.block_range(index).and_then(SourceSpan::from_range)
                && let Some(span) = sources.map_reader_span(span)
                && let Some(range) = sources.lookup_range(span)
            {
                location_field(w, &range);
            }
        };
        let doc = &self.doc;
        let mut w = JsonWriter::new();
        w.object(|w| {
            w.field_str("format", &self.format)
                .field_usize("blocks", doc.blocks.len());
            w.field("metadata", |w| {
                w.array(|w| {
                    for key in doc.meta.0.keys() {
                        w.item_str(key);
                    }
                });
            });
            w.field("outline", |w| {
                w.array(|w| {
                    for &index in blocks {
                        let block = &doc.blocks[index];
                        if let Block::Header(b) = block {
                            w.item(|w| {
                                w.object(|w| {
                                    w.field_i64("level", b.0)
                                        .field_str("id", &b.1.id)
                                        .field_str("text", &plain(&b.2));
                                    place(w, index);
                                    let section = part(index).and_then(|part| sections.get(part));
                                    if let Some(section) =
                                        section.and_then(|part| self.locator(part))
                                    {
                                        w.field_str("section", &section);
                                    }
                                });
                            });
                        }
                    }
                });
            });
            w.field_raw("revision", &revision_json(&self.revision));
            w.field("parts", |w| {
                w.array(|w| {
                    for &index in blocks {
                        let block = &doc.blocks[index];
                        w.item(|w| {
                            w.object(|w| {
                                w.field_str("kind", block_kind_name(block));
                                place(w, index);
                            });
                        });
                    }
                });
            });
        });
        w.into_string()
    }

    /// Returns the text of the document, or of the part at `address`, with
    /// at most `tokens` tokens, as a JSON object. The text of a text format
    /// is the source text. A cell range has one line for each row with text
    /// and a tab between two cells. The text of each other part is Markdown.
    /// With `envelope`, the text is in an untrusted-content envelope.
    ///
    /// # Errors
    ///
    /// [`ExtractError::Address`] for an address that names another source or
    /// no part, and [`ExtractError::Write`] when the read of the part or the
    /// Markdown writer fails.
    pub fn extract(
        &self,
        address: Option<&str>,
        tokens: usize,
        envelope: bool,
        cx: &mut Context,
    ) -> Result<String, ExtractError> {
        let source = self.revision.source_id.as_str();
        let (text, address) = match address {
            Some(address) => {
                let part = self.part(address)?;
                (self.part_text(&part, cx)?, self.locator(&part))
            }
            None => match &self.text {
                Some(text) => (text.clone(), Some(source.to_owned())),
                None => (markdown(&self.doc, cx)?, Some(source.to_owned())),
            },
        };
        let Capped {
            text,
            truncated,
            estimate,
        } = cap_tokens(&text, tokens, &mut || cx.check_deadline())?;
        let text = if envelope {
            let mut meta = EnvelopeMeta::unscanned(&[]);
            meta.source_sha256 = self.revision.digest;
            if source != UNNAMED_SOURCE {
                meta = meta.with_source(source);
            }
            UntrustedEnvelope::wrap_text(text, meta)
        } else {
            text.to_owned()
        };
        let mut w = JsonWriter::new();
        w.object(|w| {
            w.field_str("text", &text)
                .field_raw("revision", &revision_json(&self.revision))
                .field_usize("tokens", estimate)
                .field_bool("truncated", truncated);
            address_field(w, address.as_deref());
            if !self.cut_text.is_empty() {
                w.field("warnings", |w| {
                    w.array(|w| {
                        for warning in &self.cut_text {
                            w.item(|w| {
                                w.object(|w| {
                                    w.field_str("code", &warning.code)
                                        .field_str("message", &warning.message);
                                });
                            });
                        }
                    });
                });
            }
        });
        Ok(w.into_string())
    }

    /// Returns each finding of `diagnostics` with its block address, as a
    /// JSON object. `sources` is the source map of the context that read the
    /// document.
    pub fn check(&self, diagnostics: &[Diagnostic], sources: &SourceMap) -> String {
        check_json(Some(self), &self.revision, diagnostics, sources, false)
    }
}

impl ShieldFinding {
    /// Returns a diagnostic at `severity` with the rule and excerpt for a threat.
    /// An incomplete scan always gives an error with the reason for the interruption.
    pub fn check_diagnostic(&self, severity: weavon_core::Severity) -> Diagnostic {
        let diagnostic = if self.is_incomplete() {
            Diagnostic::error(self.code, self.message.clone())
        } else {
            let message = format!(
                "{} The rule {} found {}.",
                self.message,
                self.rule_id,
                self.snippet.trim_end_matches('.')
            );
            Diagnostic::new(self.code, severity, message)
        };
        diagnostic.with_help(self.fix.clone())
    }
}

/// Returns findings and the source revision as JSON. With `untrusted`, each
/// finding also carries the revision, help text and the untrusted marker.
pub fn check_json(
    document: Option<&AddressedDocument>,
    revision: &Revision,
    diagnostics: &[Diagnostic],
    sources: &SourceMap,
    untrusted: bool,
) -> String {
    let revision = revision_json(revision);
    let mut w = JsonWriter::new();
    w.object(|w| {
        w.field("findings", |w| {
            w.array(|w| {
                for diagnostic in diagnostics {
                    w.item(|w| {
                        write_finding(
                            w,
                            document,
                            diagnostic,
                            sources,
                            untrusted.then_some(revision.as_str()),
                        )
                    });
                }
            });
        });
        w.field_raw("revision", &revision);
    });
    w.into_string()
}

fn write_finding(
    w: &mut JsonWriter,
    document: Option<&AddressedDocument>,
    diagnostic: &Diagnostic,
    sources: &SourceMap,
    revision: Option<&str>,
) {
    w.object(|w| {
        let address = document.and_then(|doc| {
            let span = diagnostic.primary?;
            doc.address(doc.block_at(span.start as usize)?)
        });
        let location = diagnostic
            .primary
            .and_then(|span| sources.lookup_range(span));
        w.field_str("code", &diagnostic.code)
            .field_str("severity", diagnostic.severity.as_str())
            .field_str("message", &diagnostic.message);
        if let Some(revision) = revision {
            w.field_bool("untrusted", true)
                .field_raw("revision", revision)
                .field_str("help", diagnostic.help.as_deref().unwrap_or_default());
        }
        address_field(w, address.as_deref());
        if let Some(range) = &location {
            location_field(w, range);
        }
        if diagnostic.code != "W_SHIELD_INCOMPLETE"
            && (diagnostic.help.is_some() || diagnostic.suggestion.is_some())
        {
            let text = diagnostic.help.clone().unwrap_or_else(|| {
                weavon_ast::join_text!(
                    "Use `",
                    diagnostic.suggestion.as_deref().unwrap_or_default(),
                    "`."
                )
            });
            w.field("fix", |w| {
                w.object(|w| {
                    w.field_str("text", &text);
                    if let (Some(suggestion), Some(_)) = (&diagnostic.suggestion, &location) {
                        w.field_str("kind", "edit").field_str("replace", suggestion);
                    }
                });
            });
        }
    });
}

fn location_field(w: &mut JsonWriter, range: &SourceRange) {
    w.field("location", |w| {
        w.object(|w| {
            w.field_u64("start_line", u64::from(range.start.line))
                .field_u64("start_col", u64::from(range.start.col))
                .field_u64("end_line", u64::from(range.end.line))
                .field_u64("end_col", u64::from(range.end.col));
        });
    });
}

/// Returns the revision of the input `bytes` of `source`.
pub fn revision(source: &str, bytes: &[u8]) -> Revision {
    Revision::new(
        source,
        Sha256Digest::of(bytes),
        AnalysisId::new(weavon_ast::join_text!("weavon-", WEAVON_VERSION, "/blocks")),
    )
}

/// Returns the analysis identifier, including the layout fingerprint when bound.
pub fn analysis_id(revision: &Revision) -> String {
    let version = &revision.analysis.segmentation_version;
    match revision.analysis.fingerprint {
        Some(digest) => format!("{version}/{digest}"),
        None => version.clone(),
    }
}

/// Returns `{"source", "source_sha256", "analysis_id"}` of a revision.
pub fn revision_json(revision: &Revision) -> String {
    let mut w = JsonWriter::new();
    w.object(|w| {
        w.field_str("source", &revision.source_id)
            .field_str("source_sha256", &revision.digest.to_string())
            .field_str("analysis_id", &analysis_id(revision));
    });
    w.into_string()
}

/// Parses an address. An address with no `#` names a part of the unnamed
/// source, for example `b2`.
///
/// # Errors
///
/// [`ExtractError::Address`] for an address that is not valid.
pub fn locate(address: &str) -> Result<Locator, ExtractError> {
    let (path, at) = if address.contains('#') {
        (address, None)
    } else {
        (UNNAMED_SOURCE, Some(address))
    };
    let parsed = parse_locator(path, at)
        .and_then(|(path, part)| Locator::new(path, part.ok_or(LocatorError::EmptyPart)?));
    parsed.map_err(|error: LocatorError| {
        ExtractError::Address(weavon_ast::join_text!(
            "the address `",
            address,
            "` is not valid. ",
            error
        ))
    })
}

fn address_field(w: &mut JsonWriter, address: Option<&str>) {
    if let Some(address) = address {
        w.field_str("address", address);
    }
}

fn markdown(doc: &Pandoc, cx: &mut Context) -> Result<String, Error> {
    let spec = formats::format_spec_with_mode("llm-markdown", CompatMode::Native);
    let writer = formats::writer_with_mode(&spec.name, CompatMode::Native)
        .ok_or_else(|| Error::UnknownWriter("llm-markdown".into_text()))?;
    let mut options = WriterOptions::default();
    options.extensions = spec.extensions_with_mode(CompatMode::Native)?;
    options.native_features = true;
    Ok(match writer.write(doc, &options, cx)? {
        Output::Text(text) => text.into_string(),
        Output::Binary(_) => String::new(),
    })
}

fn plain(inlines: &Vec<Inline>) -> String {
    let mut out = String::new();
    query_inlines(inlines, |inline| match inline {
        Inline::Str(text) => out.push_str(text),
        Inline::Code(b) => out.push_str(&b.1),
        Inline::Space | Inline::SoftBreak | Inline::LineBreak => out.push(' '),
        _ => {}
    });
    out
}

#[derive(Debug, PartialEq)]
struct Capped<'t> {
    text: &'t str,
    truncated: bool,
    estimate: usize,
}

fn cap_tokens<'t, E>(
    text: &'t str,
    cap: usize,
    check: &mut dyn FnMut() -> Result<(), E>,
) -> Result<Capped<'t>, E> {
    if text.len().div_ceil(4) <= cap {
        let estimate = upper_token_estimate_with_check(text, check)?;
        if estimate <= cap {
            return Ok(Capped {
                text,
                truncated: false,
                estimate,
            });
        }
    }
    let start = |end: usize| {
        let end = (0..=end)
            .rev()
            .find(|&end| text.is_char_boundary(end))
            .unwrap_or_default();
        text.get(..end).unwrap_or_default()
    };
    let (mut fits, mut over) = (
        0,
        text.len().min(cap.saturating_mul(4).saturating_add(4)) + 1,
    );
    while over - fits > 1 {
        let middle = fits + (over - fits) / 2;
        if upper_token_estimate_with_check(start(middle), check)? <= cap {
            fits = middle;
        } else {
            over = middle;
        }
    }
    let start = start(fits);
    let cut = match start.rfind([' ', '\n']) {
        Some(end) if !start.at(..end).trim_end().is_empty() => start.at(..end),
        _ => start,
    };
    let text = cut.trim_end();
    Ok(Capped {
        text,
        truncated: true,
        estimate: upper_token_estimate_with_check(text, check)?,
    })
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;

    use super::*;

    fn capped(text: &str, cap: usize) -> Capped<'_> {
        let Ok(capped) = cap_tokens(text, cap, &mut || Ok::<_, Infallible>(()));
        capped
    }

    #[test]
    fn cap_tokens_keeps_a_start_of_the_text_within_the_cap() {
        let cut = |text| Capped {
            text,
            truncated: true,
            estimate: upper_token_estimate(text),
        };
        let texts = [
            String::new(),
            "one two three".to_owned(),
            "word ".repeat(1000),
            "line\r\n".repeat(300),
            "é".repeat(999),
            "東京".repeat(500),
            "a,".repeat(700),
            "🙂 x".repeat(300),
            format!(" {}", "x".repeat(50)),
        ];
        for text in &texts {
            for cap in [0, 1, 3, 10, 100, 5000, usize::MAX] {
                let Capped {
                    text: start,
                    truncated,
                    estimate,
                } = capped(text, cap);
                assert!(text.starts_with(start), "{cap}");
                assert_eq!(estimate, upper_token_estimate(start), "{cap}");
                assert_eq!(truncated, upper_token_estimate(text) > cap, "{cap}");
                if truncated {
                    assert!(upper_token_estimate(start) <= cap, "{cap}: {start}");
                    assert!(!start.ends_with(char::is_whitespace), "{cap}: {start}");
                } else {
                    assert_eq!(start, text);
                }
            }
        }
        assert_eq!(capped("one two three four", 3), cut("one two"));
        assert_eq!(capped("one\r\ntwo\r\nthree four", 3), cut("one\r\ntwo"));
        assert_eq!(capped("🙂a", 3), cut("🙂"));
        assert_eq!(capped("東aa", 2), cut("東"));
        let spaced = format!(" {}", "x".repeat(50));
        assert_eq!(capped(&spaced, 5), cut(&spaced[..20]));
        for (text, at_least) in [("東京都", 3), ("🙂🙂", 4), ("привет мир", 3)] {
            assert!(upper_token_estimate(text) >= at_least, "{text}");
        }
    }

    #[test]
    fn a_check_that_fails_in_a_long_text_stops_cap_tokens() {
        let text = "word ".repeat(200_000);
        let mut calls = 0;
        let mut check = || {
            calls += 1;
            if calls < 5 { Ok(()) } else { Err("stop") }
        };
        assert_eq!(cap_tokens(&text, usize::MAX, &mut check), Err("stop"));
    }

    #[test]
    fn a_cancel_stops_extract() {
        let mut cx = Context::pure();
        let document =
            AddressedDocument::read(b"Text.\n", None, None, false, false, &mut cx).unwrap();
        let token = weavon_core::CancelToken::new();
        token.cancel();
        cx.set_cancel_token(Some(token));
        let extracted = document.extract(None, usize::MAX, false, &mut cx);
        assert!(matches!(
            extracted,
            Err(ExtractError::Write(Error::Cancelled))
        ));
    }

    #[test]
    fn each_address_gives_the_recorded_result() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../weavon-c/tests/parity");
        let version = weavon_ast::join_text!("weavon-", WEAVON_VERSION, "/");
        let expected = std::fs::read_to_string(dir.join("expected/addresses.json"))
            .unwrap()
            .replace("weavon-VERSION/", &version);
        let expected: serde_json::Value = serde_json::from_str(&expected).unwrap();
        for (fixture, expected) in expected.as_object().unwrap() {
            if expected["inspect"]["format"] == "pdf" && !cfg!(feature = "reader-pdf") {
                continue;
            }
            let source = format!("addresses/{fixture}");
            let bytes = std::fs::read(dir.join(&source)).unwrap();
            let mut cx = Context::pure();
            let document =
                AddressedDocument::read(&bytes, Some(&source), None, false, false, &mut cx)
                    .unwrap();
            let inspected: serde_json::Value = serde_json::from_str(&document.inspect()).unwrap();
            assert_eq!(inspected, expected["inspect"], "{fixture}");
            for (address, expected) in expected["read"].as_object().unwrap() {
                let read = match document.extract(Some(address), DEFAULT_TOKENS, false, &mut cx) {
                    Ok(json) => serde_json::from_str(&json).unwrap(),
                    Err(ExtractError::Address(error)) => serde_json::json!({ "error": error }),
                    Err(ExtractError::Write(error)) => panic!("{fixture} {address}: {error}"),
                };
                assert_eq!(&read, expected, "{fixture} {address}");
            }
        }
    }

    #[cfg(feature = "format-office")]
    fn read_fixture(fixture: &str, from: &str) -> Result<AddressedDocument, Error> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../weavon-c/tests/parity/addresses");
        let bytes = std::fs::read(dir.join(fixture)).unwrap();
        AddressedDocument::read(&bytes, None, Some(from), false, false, &mut Context::pure())
    }

    #[cfg(feature = "format-office")]
    #[test]
    fn the_format_has_lower_case_and_keeps_its_extension_changes() {
        for (fixture, from, format) in [
            ("contract.md", "Markdown", "markdown"),
            ("contract.md", "MARKDOWN+Smart", "markdown+smart"),
            (
                "book.xlsx",
                "XLSX-east_asian_line_breaks",
                "xlsx-east_asian_line_breaks",
            ),
            ("book.ods", "ODS", "ods"),
        ] {
            assert_eq!(read_fixture(fixture, from).unwrap().format(), format);
        }
    }

    #[cfg(feature = "format-office")]
    #[test]
    fn each_format_refuses_an_unknown_extension() {
        for (fixture, format) in [
            ("contract.md", "markdown"),
            ("book.xlsx", "xlsx"),
            ("book.ods", "ods"),
        ] {
            let read = read_fixture(fixture, &format!("{format}+nonexistent_ext"));
            let expected = Error::UnsupportedExtension {
                extension: "nonexistent_ext".into(),
                format: format.into(),
            };
            assert_eq!(read.err(), Some(expected));
        }
    }

    #[cfg(feature = "format-office")]
    #[test]
    fn the_last_address_of_a_document_respects_the_deadline() {
        let document = read_fixture("book.xlsx", "xlsx").unwrap();
        let mut cx = Context::pure();
        cx.set_deadline(Some(std::time::Instant::now()));
        assert_eq!(document.last_address(&cx), None);
        cx.set_deadline(None);
        assert_eq!(
            document.last_address(&cx).as_deref(),
            Some("-#Q1%23A%25C/A1:B2")
        );
    }

    #[cfg(feature = "format-office")]
    fn ods_of_rows(rows: &str) -> Vec<u8> {
        const NS: &str = "urn:oasis:names:tc:opendocument:xmlns";
        let content = format!(
            "<office:document-content xmlns:office=\"{NS}:office:1.0\" xmlns:table=\"{NS}:table:1.0\" xmlns:text=\"{NS}:text:1.0\"><office:body><office:spreadsheet><table:table table:name=\"S1\">{rows}</table:table></office:spreadsheet></office:body></office:document-content>"
        );
        let mut zip = weavon_archive::zip::ArchiveWriter::new();
        for (name, text) in [
            ("mimetype", "application/vnd.oasis.opendocument.spreadsheet"),
            ("content.xml", &content),
        ] {
            zip.write_stored(name, text.as_bytes()).unwrap();
        }
        zip.finish().unwrap()
    }

    #[cfg(feature = "format-office")]
    #[test]
    fn only_empty_cells_in_a_row_with_text_count_for_the_cell_limit() {
        let cell =
            |text: &str| format!("<table:table-cell><text:p>{text}</text:p></table:table-cell>");
        let gap =
            |count: u32| format!("<table:table-cell table:number-columns-repeated=\"{count}\"/>");
        let row = |cells: String| format!("<table:table-row>{cells}</table:table-row>");
        let cx = &mut Context::pure();
        cx.limits.max_table_cells = 100;
        let sparse = ods_of_rows(&format!(
            "{}<table:table-row table:number-rows-repeated=\"1048574\">{}</table:table-row>{}",
            row(cell("top")),
            gap(16384),
            row(cell("bot")),
        ));
        let document =
            AddressedDocument::read(&sparse, None, Some("ods"), false, false, cx).unwrap();
        let mut text = |address| {
            let json = document
                .extract(address, DEFAULT_TOKENS, false, cx)
                .unwrap();
            let json: serde_json::Value = serde_json::from_str(&json).unwrap();
            json["text"].as_str().unwrap().to_owned()
        };
        assert_eq!(text(Some("S1/A1:A1048576")), "top\nbot");
        let whole = text(None);
        assert!(whole.contains("top") && whole.contains("bot"), "{whole}");
        assert_eq!(document.address(1).unwrap(), "-#S1/A1:A1048576");

        let wide = row(cell("a") + &gap(60) + &cell("z"));
        let read = AddressedDocument::read(
            &ods_of_rows(&wide.repeat(2)),
            None,
            Some("ods"),
            false,
            false,
            cx,
        );
        let error = read.err().unwrap().to_string();
        assert!(error.contains("more empty cells than the limit"), "{error}");
    }

    #[test]
    fn a_number_resolves_to_a_block_only_when_it_holds_one_whole_block() {
        let text = b"# 4.1 Price\n\n# 4.2 Late\n\nA fee.\n";
        let document =
            AddressedDocument::read(text, None, None, false, false, &mut Context::pure()).unwrap();
        assert_eq!(document.resolve_block("h4.1").unwrap(), 0);
        let Err(ExtractError::Address(error)) = document.resolve_block("h4.2") else {
            panic!("a section of two blocks resolved to one block");
        };
        assert_eq!(
            error,
            "the address `h4.2` names more than one block; \
             give the address of one block that `inspect` lists"
        );
    }

    #[test]
    fn inspect_lists_the_blocks_of_the_address() {
        let text = b"# 4.1 Price\n\nFixed.\n\n# 4.2 Late\n\nA fee.\n";
        let cx = &mut Context::pure();
        let document = AddressedDocument::read(text, None, None, false, false, cx).unwrap();
        let inspected = document
            .inspect_part(&SourceMap::new(), Some("h4.2"), cx)
            .unwrap();
        let inspected: serde_json::Value = serde_json::from_str(&inspected).unwrap();
        assert_eq!(
            inspected["parts"],
            serde_json::json!([
                {"kind": "Header", "address": "-#b3"},
                {"kind": "Para", "address": "-#b4"}
            ])
        );
        assert_eq!(inspected["outline"][0]["section"], "-#h4.2");
        assert!(matches!(
            document.inspect_part(&SourceMap::new(), Some("h9"), cx),
            Err(ExtractError::Address(_))
        ));
    }

    #[test]
    fn a_finding_with_no_location_has_no_edit_fix() {
        let mut cx = Context::pure();
        let document =
            AddressedDocument::read(b"Text.\n", None, None, false, false, &mut cx).unwrap();
        let diagnostic = Diagnostic::warning("W005", "no target").with_suggestion("#title");
        let checked: serde_json::Value =
            serde_json::from_str(&document.check(&[diagnostic], cx.source_map())).unwrap();
        assert_eq!(
            checked["findings"],
            serde_json::json!([{"code": "W005", "severity": "warning", "message": "no target", "fix": {"text": "Use `#title`."}}])
        );
    }
}
