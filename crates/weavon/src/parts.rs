//! The parts of a document that an address of `docs/adr/0002-locators.md`
//! names. [`crate::document_tools`] and the commands `index`, `grep` and
//! `read` of `weavon-cli` use this module, so each interface gives the same
//! blocks, slides, sections and cell ranges.

mod clause;
pub mod sheets;

use std::collections::HashMap;

use weavon_ast::{Block, Caption, Inline, Pandoc, Row, Table};
use weavon_core::locator::{BlockNo, Clause, FormatFamily, Locator, PageNo, Part};
use weavon_core::shared::stringify;
use weavon_core::{CompatMode, FormatId};
pub use weavon_scene::SceneContext;
use weavon_scene::tree::{NodeRef, nodes};
use weavon_scene::{Attach, SceneDoc};

use self::clause::Number;
use crate::formats::format_spec_with_mode;

/// The text of one part of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartText {
    /// The place of the text.
    pub part: Part,
    /// The text is a heading.
    pub heading: bool,
    /// The plain text.
    pub text: String,
}

/// Why an address names no text of the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartError {
    /// The document has no such part, or more than one.
    Address(String),
    /// The cells of the part need more space than the limit.
    TooLarge(String),
}

/// Structured reason an address failed to resolve to one part.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PartErrorKind {
    /// The address is invalid or names no matching part.
    Address(String),
    /// The address matched more than one heading or clause.
    Ambiguous(String),
    /// The cells of the part need more space than the limit.
    TooLarge(String),
}

impl From<PartError> for PartErrorKind {
    fn from(error: PartError) -> Self {
        match error {
            PartError::Address(text) => Self::Address(text),
            PartError::TooLarge(text) => Self::TooLarge(text),
        }
    }
}

impl From<PartErrorKind> for PartError {
    fn from(error: PartErrorKind) -> Self {
        match error {
            PartErrorKind::Address(text) | PartErrorKind::Ambiguous(text) => Self::Address(text),
            PartErrorKind::TooLarge(text) => Self::TooLarge(text),
        }
    }
}

fn shown(path: &str) -> &str {
    if path == crate::document_tools::UNNAMED_SOURCE {
        "the document"
    } else {
        path
    }
}

fn address(path: &str, part: &Part) -> String {
    Locator::new(path, part.clone())
        .map_or_else(|_| part.to_string(), |locator| locator.to_string())
}

/// Checks that a document in the format `format` can have the part `part`.
///
/// # Errors
///
/// [`PartError::Address`], with the form of an address in this format.
pub fn check_family(path: &str, format: &str, part: &Part) -> Result<(), PartError> {
    let family = match FormatId::from_name(format) {
        Some(FormatId::Pdf | FormatId::Pptx) => FormatFamily::FixedPages,
        _ if is_spreadsheet(format) => FormatFamily::Spreadsheet,
        _ => FormatFamily::Flow,
    };
    part.check_family(family).map_err(|error| {
        PartError::Address(weavon_data::concat_slices(&[
            shown(path),
            " is a ",
            format,
            " file, and ",
            &part.to_string(),
            " is not an address in it. ",
            &error.to_string(),
            ".",
        ]))
    })
}

/// Returns `true` for the OpenDocument spreadsheet format. `format` is a format
/// specification in any letter case.
pub fn is_ods_format(format: &str) -> bool {
    format_spec_with_mode(format, CompatMode::Native).name == "ods"
}

/// Returns `true` for a format whose addresses hold the names of its sheets.
/// `format` is a format specification in any letter case, for example
/// `XLSX+east_asian_line_breaks`.
pub fn is_spreadsheet(format: &str) -> bool {
    let name = format_spec_with_mode(format, CompatMode::Native).name;
    is_ods_format(&name) || FormatId::from_name(&name) == Some(FormatId::Xlsx)
}

/// Returns `true` for the name of an OpenDocument spreadsheet file.
pub fn is_ods_file(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("ods"))
}

/// Returns the part of each top-level block of a document in the format
/// `format`. A block of a presentation counts from the title of its slide.
pub fn block_parts(format: &str, blocks: &[Block]) -> Vec<Part> {
    if FormatId::from_name(format) == Some(FormatId::Pptx) {
        let slides = blocks.chunk_by(|_, next| !matches!(next, Block::Header(_)));
        return (1..)
            .map_while(PageNo::new)
            .zip(slides)
            .flat_map(|(position, blocks)| {
                let slide = match blocks.first() {
                    Some(Block::Header(header)) => header
                        .1
                        .id
                        .strip_prefix("slide-")
                        .and_then(|n| n.parse().ok())
                        .and_then(PageNo::new),
                    _ => None,
                };
                page_parts(slide.unwrap_or(position), blocks.len())
            })
            .collect();
    }
    block_numbers(blocks.len())
        .map(|block| Part::DocBlock { block })
        .collect()
}

fn block_numbers(count: usize) -> impl Iterator<Item = BlockNo> {
    (1..).map_while(BlockNo::new).take(count)
}

fn page_parts(page: PageNo, count: usize) -> impl Iterator<Item = Part> {
    block_numbers(count).map(move |block| Part::Block { page, block })
}

/// Reads the blocks of each page of a PDF file. Each page has its own block
/// numbers, so a page gives the same parts in each selection of pages. The
/// warnings of the reader come first, for example `W_PDF_PAGE_TRUNCATED`
/// for a cut font CMap. A page with no text goes through the OCR hook of
/// [`crate::formats::set_pdf_ocr`], and the warnings of these pages come
/// last.
///
/// # Errors
///
/// The errors of [`weavon_pdf::extract_pdf_pages`].
#[cfg(feature = "reader-pdf")]
pub fn pdf_blocks(
    bytes: &[u8],
    context: &weavon_core::Context,
) -> weavon_core::Result<(Vec<Part>, Vec<Block>, Vec<weavon_core::Diagnostic>)> {
    let mut pdf = weavon_pdf::extract_pdf_pages(bytes, context)?;
    let pages = pdf.page_blocks().collect::<weavon_core::Result<Vec<_>>>()?;
    let mut warnings = pdf.diagnostics().to_vec();
    let (mut parts, mut found) = (Vec::new(), Vec::new());
    let host = weavon_core::PureHost::default().with_sandboxed(context.is_sandboxed());
    let mut one_page = weavon_core::Context::new(host.boxed());
    one_page.limits = context.limits;
    one_page.set_deadline(context.deadline());
    one_page.set_cancel_token(context.cancel_token().cloned());
    for (number, mut blocks) in pages {
        let Some(page) = PageNo::new(number.get()) else {
            break;
        };
        if blocks.is_empty() {
            let copy = weavon_pdf::copy_pdf_page(bytes, number.get() as usize, context)?;
            let options = weavon_core::ReaderOptions::default();
            blocks =
                crate::formats::read_pdf(&copy, &options, &mut one_page, Some(page.get()))?.blocks;
        }
        parts.extend(page_parts(page, blocks.len()));
        found.extend(blocks);
    }
    warnings.extend_from_slice(one_page.diagnostics());
    Ok((parts, found, warnings))
}

#[cfg(feature = "reader-pdf")]
pub(crate) fn cut_text_warnings(
    diagnostics: &[weavon_core::Diagnostic],
) -> Vec<weavon_core::Diagnostic> {
    diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == weavon_pdf::PAGE_TRUNCATED_DIAGNOSTIC_CODE)
        .cloned()
        .collect()
}

#[cfg(not(feature = "reader-pdf"))]
pub(crate) fn cut_text_warnings(_: &[weavon_core::Diagnostic]) -> Vec<weavon_core::Diagnostic> {
    Vec::new()
}

#[cfg(not(feature = "reader-pdf"))]
pub(crate) fn pdf_blocks(
    _: &[u8],
    _: &weavon_core::Context,
) -> weavon_core::Result<(Vec<Part>, Vec<Block>, Vec<weavon_core::Diagnostic>)> {
    Err(weavon_core::Error::UnknownReader("pdf".into()))
}

/// Returns the text of `block` as the `read` tool gives it. Each paragraph,
/// line and table row is one line, and a tab separates the cells of a row.
pub fn block_text(block: &Block) -> String {
    let mut text = String::new();
    push_block(block, &mut text);
    text
}

struct Piece {
    part: Part,
    level: Option<i64>,
    number: Option<Number>,
    #[cfg(feature = "format-office")]
    label_len: usize,
    text: String,
}

/// The text of a document in pieces. A piece is a top-level block, or a
/// clause in a block.
pub struct Pieces(Vec<Piece>);

/// The text that an address names.
pub struct Selection {
    /// The text of each part.
    pub texts: Vec<PartText>,
    /// The text holds all of each part.
    pub whole_parts: bool,
}

impl Pieces {
    /// Splits the blocks `blocks` with the parts `parts`.
    pub fn of_blocks(blocks: &[Block], parts: &[Part]) -> Self {
        Self::with_labels(blocks, parts, &Labels::new())
    }

    /// Splits the document `doc` with the parts `parts`. `scene` gives the
    /// numbers that Word counts, which the text of the blocks does not hold.
    pub fn of_document(doc: &Pandoc, parts: &[Part], scene: Option<&SceneDoc>) -> Self {
        let labels = scene.map(|scene| word_labels(scene, doc));
        Self::with_labels(&doc.blocks, parts, &labels.unwrap_or_default())
    }

    fn with_labels(blocks: &[Block], parts: &[Part], labels: &Labels<'_>) -> Self {
        let mut pieces = Vec::new();
        for (block, part) in blocks.iter().zip(parts) {
            push_pieces(block, labels, part, &mut pieces);
        }
        clause::drop_numbers_of_body_text(&mut pieces);
        Pieces(pieces)
    }

    /// Returns the text of each part.
    pub fn texts(&self) -> Vec<PartText> {
        texts(&self.0)
    }

    /// Returns the part and the number of each heading whose number no other
    /// heading shows.
    pub fn numbered_headings(&self) -> Vec<(&Part, Part)> {
        let numbers = || {
            self.0
                .iter()
                .filter(|piece| piece.level.is_some())
                .filter_map(|piece| Some((&piece.part, &piece.number.as_ref()?.clause)))
        };
        let mut counts: HashMap<&[std::num::NonZeroU32], usize> = HashMap::new();
        for (_, clause) in numbers() {
            *counts.entry(clause.parts()).or_default() += 1;
        }
        numbers()
            .filter(|(_, clause)| counts.get(clause.parts()) == Some(&1))
            .map(|(part, clause)| {
                let clause = clause.clone();
                (part, Part::Heading { clause })
            })
            .collect()
    }

    /// Returns the text of the part `part` of the document `path`.
    ///
    /// # Errors
    ///
    /// [`PartError::Address`] for a part with no text, and for a number that
    /// no heading or more than one heading has.
    pub fn select(&self, path: &str, part: &Part) -> Result<Selection, PartError> {
        self.select_checked(path, part).map_err(Into::into)
    }

    /// Returns the text of the part `part` of the document `path`, keeping
    /// missing and ambiguous heading errors distinct.
    ///
    /// # Errors
    ///
    /// [`PartErrorKind::Address`] when no part matches, or
    /// [`PartErrorKind::Ambiguous`] when more than one heading or clause matches.
    pub fn select_checked(&self, path: &str, part: &Part) -> Result<Selection, PartErrorKind> {
        if let Part::Heading { clause } = part {
            return self.section_checked(path, clause);
        }
        let found = |piece: &Piece| holds(part, &piece.part);
        let Some(start) = self.0.iter().position(found) else {
            let ends = self.0.first().zip(self.0.last());
            return Err(no_part(path, part, ends.map(|(a, b)| (&a.part, &b.part))).into());
        };
        let (_, rest) = self.0.split_at(start);
        let len = rest.iter().take_while(|piece| found(piece)).count();
        Ok(Selection {
            texts: texts(&rest[..len]),
            whole_parts: true,
        })
    }

    fn section_range_checked(
        &self,
        path: &str,
        number: &Clause,
    ) -> Result<std::ops::Range<usize>, PartErrorKind> {
        let found = clause::headings_or_else_paragraphs(&self.0, number);
        let &[start] = found.as_slice() else {
            let name = shown(path);
            if found.is_empty() {
                return Err(PartErrorKind::Address(weavon_ast::join_text!(
                    name,
                    " has no heading or clause with the number ",
                    number,
                    "."
                )));
            }
            let candidates: Vec<String> = found
                .iter()
                .map(|&at| address(path, &self.0[at].part))
                .collect();
            return Err(PartErrorKind::Ambiguous(weavon_data::concat_slices(&[
                name,
                " has ",
                &candidates.len().to_string(),
                " headings or clauses with the number ",
                &number.to_string(),
                ". Read ",
                &candidates.join(" or "),
                ".",
            ])));
        };
        Ok(start..start + clause::section_len(&self.0[start..]))
    }

    #[cfg(feature = "format-office")]
    pub(crate) fn word_section(
        &self,
        path: &str,
        number: &Clause,
        paragraphs: &[weavon_docx::edit::DocxParagraph],
    ) -> Result<std::ops::Range<usize>, PartErrorKind> {
        let range = self.section_range_checked(path, number)?;
        let stale = || {
            PartErrorKind::Address(weavon_ast::join_text!(
                "Cannot align h",
                number,
                " with the document paragraphs."
            ))
        };
        let boundary = |at: usize| {
            let piece = &self.0[at];
            let text = &piece.text[piece.label_len..];
            let matches = |other: &str| text.split_whitespace().eq(other.split_whitespace());
            let occurrences = self
                .0
                .iter()
                .enumerate()
                .filter_map(|(i, p)| matches(&p.text[p.label_len..]).then_some(i));
            let mut native = paragraphs
                .iter()
                .enumerate()
                .filter_map(|(i, p)| matches(&p.text).then_some(i));
            let mut result = None;
            for i in occurrences {
                let paragraph = native.next().ok_or_else(stale)?;
                if i == at {
                    result = Some(paragraph);
                }
            }
            if native.next().is_some() {
                return Err(stale());
            }
            result.ok_or_else(stale)
        };
        let start = boundary(range.start)?;
        let end = if range.end == self.0.len() {
            paragraphs.len()
        } else {
            boundary(range.end)?
        };
        (start < end).then_some(start..end).ok_or_else(stale)
    }

    fn section_checked(&self, path: &str, number: &Clause) -> Result<Selection, PartErrorKind> {
        let start = self.section_range_checked(path, number)?.start;
        let (before, rest) = self.0.split_at(start);
        let (section, after) = rest.split_at(clause::section_len(rest));
        let cuts = |left: Option<&Piece>, right: Option<&Piece>| {
            left.zip(right).is_some_and(|(a, b)| a.part == b.part)
        };
        Ok(Selection {
            texts: section
                .chunk_by(|a, b| a.part == b.part && a.level.is_none() && b.level.is_none())
                .map(text)
                .collect(),
            whole_parts: !cuts(before.last(), section.first())
                && !cuts(section.last(), after.first()),
        })
    }
}

/// Returns `true` when the page or block `wanted` holds the block `part`.
pub fn holds(wanted: &Part, part: &Part) -> bool {
    match (part, wanted) {
        (Part::Block { page, .. }, Part::Page { page: wanted }) => page == wanted,
        (part, wanted) => part == wanted,
    }
}

/// Returns the error for a part that the document does not have. `ends` has
/// the first and the last part of the document.
pub fn no_part(path: &str, part: &Part, ends: Option<(&Part, &Part)>) -> PartError {
    let ends = match ends {
        Some((first, last)) => weavon_data::concat_slices(&[
            "Its parts are ",
            &first.to_string(),
            " to ",
            &last.to_string(),
            ".",
        ]),
        None => "It has no text.".to_owned(),
    };
    PartError::Address(weavon_data::concat_slices(&[
        shown(path),
        " has no part ",
        &part.to_string(),
        " with text. ",
        &ends,
    ]))
}

fn texts(pieces: &[Piece]) -> Vec<PartText> {
    pieces.chunk_by(|a, b| a.part == b.part).map(text).collect()
}

fn text(pieces: &[Piece]) -> PartText {
    let texts: Vec<&str> = pieces.iter().map(|piece| piece.text.as_str()).collect();
    PartText {
        part: pieces[0].part.clone(),
        heading: matches!(pieces, [piece] if piece.level.is_some()),
        text: texts.join("\n"),
    }
}

/// The number that Word counts for a paragraph, for example `4.2.`. The text
/// of the paragraph does not hold it.
type Labels<'a> = HashMap<*const Block, &'a str>;

/// Returns `true` for a DOCX file with a `numPr` element. Word counts numbers
/// only in such a file.
///
/// # Errors
///
/// The cancel token is set or the deadline of `context` passed.
#[cfg(feature = "format-office")]
pub fn has_word_numbers(bytes: &[u8], context: &weavon_core::Context) -> weavon_core::Result<bool> {
    let Ok(mut archive) = weavon_archive::zip::Archive::open(
        bytes,
        weavon_archive::zip::ArchiveLimits::from_limits(&context.limits),
    ) else {
        return Ok(false);
    };
    let parts: Vec<String> = archive
        .entry_names()
        .into_iter()
        .filter(|name| name.ends_with(".xml"))
        .map(str::to_owned)
        .collect();
    for name in &parts {
        context.check_deadline()?;
        let part = archive.read(name).ok().flatten().unwrap_or_default();
        if part.windows(5).any(|word| word == b"numPr") {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(not(feature = "format-office"))]
pub(crate) fn has_word_numbers(_: &[u8], _: &weavon_core::Context) -> weavon_core::Result<bool> {
    Ok(false)
}

fn word_labels<'a>(scene: &'a SceneDoc, doc: &Pandoc) -> Labels<'a> {
    let nodes = nodes(doc);
    if nodes.len() != scene.mirror().len() {
        return Labels::new();
    }
    nodes
        .iter()
        .zip(scene.mirror())
        .filter_map(|(node, source)| {
            let NodeRef::Block(block) = node.node else {
                return None;
            };
            let Some(Attach::Paras { pieces }) = &source.attach else {
                return None;
            };
            let piece = pieces.first();
            let mark = scene.para(piece.para).list.as_ref()?;
            (piece.runs.start == 0).then_some((std::ptr::from_ref(block), mark.text.as_str()))
        })
        .collect()
}

fn push_pieces(block: &Block, labels: &Labels<'_>, part: &Part, out: &mut Vec<Piece>) {
    let mut text = String::new();
    let mut level = None;
    #[cfg(feature = "format-office")]
    let mut label_len = 0;
    match block {
        Block::Div(div) => {
            return div
                .1
                .iter()
                .for_each(|block| push_pieces(block, labels, part, out));
        }
        Block::Header(header) => {
            level = Some(header.0);
            if let Some(label) = labels.get(&std::ptr::from_ref(block))
                && label.contains(|c: char| c.is_ascii_digit())
            {
                text.push_str(label);
                text.push(' ');
                #[cfg(feature = "format-office")]
                {
                    label_len = text.len();
                }
            }
            push_block(block, &mut text);
        }
        Block::OrderedList(_) | Block::BulletList(_) if !labels.is_empty() => {
            let start = out.len();
            push_clauses(block, labels, part, out);
            let clauses = out.iter().skip(start);
            if clauses
                .filter_map(|piece| piece.number.as_ref())
                .any(|number| number.clause.parts().len() > 1)
            {
                return;
            }
            out.truncate(start);
            push_block(block, &mut text);
        }
        _ => push_block(block, &mut text),
    }
    text.truncate(text.trim_end_matches('\n').len());
    if !text.trim().is_empty() {
        out.push(Piece {
            part: part.clone(),
            level,
            #[cfg(feature = "format-office")]
            label_len: label_len.min(text.len()),
            number: if level.is_some() {
                Number::of_heading(&text)
            } else {
                Number::of_paragraph(&text)
            },
            text,
        });
    }
}

fn push_clauses(block: &Block, labels: &Labels<'_>, part: &Part, out: &mut Vec<Piece>) {
    let items = match block {
        Block::BulletList(items) => items,
        Block::OrderedList(list) => &list.1,
        _ => {
            let label = labels.get(&std::ptr::from_ref(block)).copied();
            let mut text = String::new();
            if let Some(label) = label {
                text.push_str(label);
                text.push(' ');
            }
            push_block(block, &mut text);
            text.truncate(text.trim_end().len());
            if !text.is_empty() {
                out.push(Piece {
                    part: part.clone(),
                    level: None,
                    number: label.and_then(Number::of_heading),
                    #[cfg(feature = "format-office")]
                    label_len: label.map_or(0, |label| (label.len() + 1).min(text.len())),
                    text,
                });
            }
            return;
        }
    };
    items
        .iter()
        .flatten()
        .for_each(|block| push_clauses(block, labels, part, out));
}

fn push_block(block: &Block, out: &mut String) {
    match block {
        Block::Plain(inlines) | Block::Para(inlines) => push_lines_at_breaks(out, inlines),
        Block::Header(header) => push_line(out, &stringify(&header.2)),
        Block::LineBlock(lines) => lines
            .iter()
            .for_each(|line| push_line(out, &stringify(line))),
        Block::CodeBlock(code) => push_line(out, &code.1),
        Block::RawBlock(_) | Block::HorizontalRule => {}
        Block::BlockQuote(blocks) => push_blocks(blocks, out),
        Block::Div(div) => push_blocks(&div.1, out),
        Block::Figure(figure) => {
            push_blocks(&figure.2, out);
            push_caption(&figure.1, out);
        }
        Block::BulletList(items) => items.iter().for_each(|item| push_blocks(item, out)),
        Block::OrderedList(list) => list.1.iter().for_each(|item| push_blocks(item, out)),
        Block::DefinitionList(items) => {
            for (term, definitions) in items {
                push_line(out, &stringify(term));
                definitions
                    .iter()
                    .for_each(|definition| push_blocks(definition, out));
            }
        }
        Block::Table(table) => push_table(table, out),
    }
}

fn push_blocks(blocks: &[Block], out: &mut String) {
    blocks.iter().for_each(|block| push_block(block, out));
}

fn push_lines_at_breaks(out: &mut String, inlines: &[Inline]) {
    inlines
        .split(|inline| matches!(inline, Inline::SoftBreak | Inline::LineBreak))
        .for_each(|line| push_line(out, &stringify(line)));
}

/// Adds the line `line` with no space around it, unless it is empty.
pub fn push_line(out: &mut String, line: &str) {
    let line = line.trim();
    if !line.is_empty() {
        out.push_str(line);
        out.push('\n');
    }
}

fn push_caption(caption: &Caption, out: &mut String) {
    push_blocks(&caption.long, out);
}

fn push_table(table: &Table, out: &mut String) {
    let rows = table
        .head
        .rows
        .iter()
        .chain(
            table
                .bodies
                .iter()
                .flat_map(|body| body.head.iter().chain(&body.body)),
        )
        .chain(&table.foot.rows);
    let mut width = 0;
    for row in rows {
        width = width.max(row.cells.len());
        push_row(row, out);
    }
    let mut caption = String::new();
    push_caption(&table.caption, &mut caption);
    let caption = one_line(&caption);
    if !caption.is_empty() {
        out.push_str(&caption);
        (1..width).for_each(|_| out.push('\t'));
        out.push('\n');
    }
}

fn push_row(row: &Row, out: &mut String) {
    for (at, cell) in row.cells.iter().enumerate() {
        if at > 0 {
            out.push('\t');
        }
        let mut text = String::new();
        push_blocks(&cell.content, &mut text);
        out.push_str(&one_line(&text));
    }
    out.push('\n');
}

fn one_line(text: &str) -> String {
    text.split(['\n', '\t'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
