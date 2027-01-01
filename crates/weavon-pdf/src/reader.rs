//! The PDF reader for born-digital PDF files (ADR 34 item 6).
//!
//! The reader parses PDF 1.0 to 1.7: classic cross-reference tables,
//! cross-reference streams and object streams. It reads the text of each
//! page with its fonts and positions. A tagged PDF gives its blocks from
//! the structure tree (`/StructTreeRoot`). An untagged page gives its
//! blocks from the layout: reading order, headings, lists, tables and
//! paragraphs.
//!
//! A page with images and no text is possibly a scanned page. The reader
//! does no OCR (optical character recognition). It calls a
//! [`PdfPageFallback`] hook for such a page, if the caller gives one.
//! Otherwise it records the warning [`SCANNED_PAGE_DIAGNOSTIC_CODE`]
//! (`ScannedPageNeedsOcr`).
//!
//! The reader is for hostile input. It limits the input size, the object
//! nesting, the decompressed stream sizes, the number of objects and
//! pages, and the parse work. Document-wide budgets limit the content
//! tokens, the lexed content bytes, the form XObject runs, the kept text
//! and the font work. These limits apply also when the caller sets no
//! deadline. The reader also checks the conversion deadline in its loops.
//!
//! An encrypted file with the standard security handler opens with
//! [`ReaderOptions::password`], as the user password or as the owner
//! password. The default password is empty, so a file with only an owner
//! password opens with the default options. The reader supports revisions
//! 2 to 4, with RC4 and AES-128 encryption. It refuses the AES-256
//! encryption of revisions 5 and 6.

pub(crate) mod budget;
pub(crate) mod cmap;
pub(crate) mod content;
mod decrypt;
pub(crate) mod document;
mod filters;
mod footnotes;
mod layout;
mod page_copy;
mod pages;
pub(crate) mod parser;
mod tables;
mod tags;
pub(crate) mod text;

use std::collections::HashMap;
use weavon_archive::gather::Gather as _;
use weavon_core::shared::{stringify_blocks, text_from};

use weavon_ast::{Block, Meta, MetaValue, Pandoc, SortColdFn as _, is_name};
use weavon_core::{Context, Diagnostic, ReaderOptions, Result, byte_source::ByteSource};

use budget::Budget;
use content::{PageContent, ResourceCache};
use document::Document;
use parser::{Dict, Object};

pub use page_copy::{copy_pdf_page, copy_pdf_page_source};
pub use pages::{PdfPages, extract_pdf_pages, stream_pdf_pages};

/// The diagnostic code of a page that has images and no extractable
/// text: the `ScannedPageNeedsOcr` warning.
pub const SCANNED_PAGE_DIAGNOSTIC_CODE: &str = "W_PDF_SCANNED_PAGE_NEEDS_OCR";

/// The diagnostic code of a structure tree that the reader cannot use,
/// for example a tree with a cycle. The reader then uses the page layout.
pub const STRUCTURE_TREE_DIAGNOSTIC_CODE: &str = "W_PDF_STRUCTURE_TREE_INVALID";

/// The diagnostic code of a content stream that the reader skips, for
/// example a stream with a filter that is not supported.
pub const STREAM_SKIPPED_DIAGNOSTIC_CODE: &str = "W_PDF_STREAM_SKIPPED";

/// The diagnostic code of a page, a document or a font CMap with more
/// content than a work limit. The reader keeps the text before the limit.
pub const PAGE_TRUNCATED_DIAGNOSTIC_CODE: &str = "W_PDF_PAGE_TRUNCATED";

/// Facts about one page that has images and no extractable text.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfPageInfo {
    /// The page number. The first page is 1.
    pub page_number: usize,
    /// The width of the media box, in points.
    pub width_pt: f64,
    /// The height of the media box, in points.
    pub height_pt: f64,
    /// The number of images on the page that are not artifacts.
    pub image_count: usize,
    /// The number of text characters on the page, without white space.
    pub text_chars: usize,
}

/// A hook that gives the blocks of a page that has no extractable text,
/// for example with OCR.
pub trait PdfPageFallback {
    /// Returns the blocks of the page, or `None` when the hook has no
    /// result. With `None`, the reader records the `ScannedPageNeedsOcr`
    /// warning.
    fn extract_page(&mut self, page: &PdfPageInfo) -> Option<Vec<Block>>;
}

/// Reads a PDF file.
///
/// A page with images and no text gives the warning
/// [`SCANNED_PAGE_DIAGNOSTIC_CODE`]. Use [`read_pdf_with_fallback`] to
/// give such pages a [`PdfPageFallback`] hook.
pub fn read_pdf(bytes: &[u8], options: &ReaderOptions, context: &mut Context) -> Result<Pandoc> {
    read_pdf_with_fallback(bytes, options, context, None)
}

/// Reads a PDF file and calls `fallback` for each page with images and no
/// extractable text.
///
/// Returns [`weavon_core::Error::Parse`] for input that is not PDF, for
/// an encrypted file that the password of `options` does not open, and for
/// input above the reader limits.
pub fn read_pdf_with_fallback(
    bytes: &[u8],
    options: &ReaderOptions,
    context: &mut Context,
    fallback: Option<&mut dyn PdfPageFallback>,
) -> Result<Pandoc> {
    read_input(Input::Bytes(bytes), options, context, fallback)
}

/// Reads a PDF at byte offsets with the same metadata, password and page
/// fallback as [`read_pdf_with_fallback`].
pub fn read_pdf_source(
    source: &dyn ByteSource,
    options: &ReaderOptions,
    context: &mut Context,
    fallback: Option<&mut dyn PdfPageFallback>,
) -> Result<Pandoc> {
    read_input(Input::Source(source), options, context, fallback)
}

enum Input<'a> {
    Bytes(&'a [u8]),
    Source(&'a dyn ByteSource),
}

fn read_input(
    input: Input<'_>,
    options: &ReaderOptions,
    context: &mut Context,
    mut fallback: Option<&mut dyn PdfPageFallback>,
) -> Result<Pandoc> {
    context.check_deadline()?;
    let mut diagnostics = Vec::new();
    let max_cells = context.limits.max_table_cells;
    let shared: &Context = context;
    let mut document = match input {
        Input::Bytes(bytes) => Document::open(bytes, shared, &options.password)?,
        Input::Source(source) => Document::open_source(source, shared, &options.password)?,
    };
    let meta = metadata(&mut document)?;
    let catalog = document.catalog()?;
    let doc_is_rtl = catalog
        .get("Lang")
        .and_then(parser::Object::as_bytes)
        .map(text::text_string)
        .is_some_and(|lang| content::is_rtl_lang(&lang));
    let pages = document.pages()?;
    let page_ids: HashMap<u32, usize> = pages
        .iter()
        .enumerate()
        .filter_map(|(index, page)| page.id.map(|id| (id, index)))
        .collect();
    let mut cache = ResourceCache::default();
    let mut budget = Budget::new(shared);
    let tree_result = tags::read_tree(&mut document, &catalog, &page_ids, &mut budget)?;
    let mcid_dirs = match &tree_result {
        Some(Ok(tree)) => tree.mcid_directions(),
        _ => HashMap::new(),
    };
    let mut contents = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        shared.check_deadline()?;
        let content = content::interpret_with_dir(
            &mut document,
            &mut cache,
            &mut budget,
            page,
            doc_is_rtl,
            index,
            &mcid_dirs,
        )?;
        report_page_diagnostics(index, &content, &mut diagnostics);
        if budget.exhausted {
            contents.push(content);
            diagnostics.push(document_truncated_warning(index, pages.len() - index - 1));
            break;
        }
        if content.truncated {
            diagnostics.push(page_truncated_warning(index));
        }
        contents.push(content);
    }
    if document.cmap_truncated {
        diagnostics.push(cmap_truncated_warning());
    }

    let mut cells_left = max_cells;
    let tagged = match tree_result {
        Some(Ok(tree)) => {
            if tree.dropped_text > 0 {
                diagnostics.push(Diagnostic::warning(
                    PAGE_TRUNCATED_DIAGNOSTIC_CODE,
                    say!("the structure tree has more alternate text than the reader work limit; the reader drops {} alternate text(s) or link target(s)", tree.dropped_text),
                ));
            }
            let built = tags::build(&tree, &contents, cells_left, shared)?;
            (!built.blocks.is_empty()).then_some(built)
        }
        Some(Err(message)) => {
            diagnostics.push(
                Diagnostic::warning(
                    STRUCTURE_TREE_DIAGNOSTIC_CODE,
                    say!("the reader ignores the structure tree: {}", message),
                )
                .with_help(cold!("The reader uses the page layout to find the blocks.")),
            );
            None
        }
        None => None,
    };
    drop(document);

    let body = layout::body_size(&contents);
    let (tagged_blocks, used_pages) = match tagged {
        Some(built) => (built.blocks, built.used_pages),
        None => (Vec::new(), Default::default()),
    };
    if !tagged_blocks.is_empty() {
        let table_cells = tagged_blocks
            .iter()
            .map(|(_, block)| table_cells(block))
            .sum::<usize>();
        cells_left = cells_left.saturating_sub(table_cells);
    }

    // Identify repeated running headers/footers across pages (>= 3 pages).
    let page_boxes: Vec<[f64; 4]> = pages.iter().map(|page| page.media_box).collect();
    let running_margins = layout::running_header_footer_runs(&contents, &page_boxes, body);

    // The blocks of each page that the structure tree does not cover (or covers
    // with no extractable body text, such as an untagged/alt-less scanned figure
    // or a lone tagged margin page number).
    let tagged_block_pages: std::collections::HashSet<usize> =
        tagged_blocks.iter().filter_map(|(page, _)| *page).collect();
    let mut tagged_text_by_page: HashMap<usize, String> = HashMap::new();
    for (page, block) in &tagged_blocks {
        let Some(page) = *page else {
            continue;
        };
        let plain = stringify_blocks(std::slice::from_ref(block));
        let trimmed = plain.trim();
        if trimmed.is_empty() {
            continue;
        }
        let entry = tagged_text_by_page.entry(page).or_default();
        if !entry.is_empty() {
            entry.push(' ');
        }
        entry.push_str(trimmed);
    }
    let tagged_non_page_num_pages: std::collections::HashSet<usize> = tagged_text_by_page
        .into_iter()
        .filter_map(|(page, text)| (!is_bare_page_number_text(text.trim())).then_some(page))
        .collect();
    let mut page_blocks: Vec<(usize, Vec<Block>)> = Vec::new();
    for (index, (page, content)) in pages.iter().zip(&contents).enumerate() {
        if !tagged_non_page_num_pages.contains(&index)
            && let Some(info) = scanned_page(index, page, content)
        {
            let blocks = fallback
                .as_deref_mut()
                .and_then(|hook| hook.extract_page(&info));
            match blocks {
                Some(blocks) => page_blocks.push((index, blocks)),
                None => diagnostics.push(scanned_warning(&info)),
            }
            continue;
        }
        if used_pages.contains(&index) && tagged_block_pages.contains(&index) {
            continue;
        }
        if used_pages.contains(&index) {
            continue;
        }
        let ignored = running_margins.get(index).map(Vec::as_slice);
        let blocks = layout::page_blocks_content(
            content,
            page.media_box,
            ignored,
            layout::body_size(std::slice::from_ref(content)),
            &mut cells_left,
            shared,
        )?;
        if !blocks.is_empty() {
            page_blocks.push((index, blocks));
        }
    }

    let first_page_tagged = used_pages.contains(&0);
    let mut blocks = merge(tagged_blocks, page_blocks);
    remove_title_block(&meta, &mut blocks, first_page_tagged);
    for diagnostic in diagnostics {
        context.emit_diagnostic(diagnostic);
    }
    Ok(Pandoc { meta, blocks })
}

fn overlapping_runs(content: &PageContent) -> Option<(&content::TextRun, &content::TextRun)> {
    const MIN_OVERLAP: f64 = 1.25;
    let mut runs: Vec<_> = content
        .runs
        .iter()
        .filter(|r| {
            !r.is_artifact
                && !r.vertical
                && r.end_x - r.x > MIN_OVERLAP * r.font_size
                && r.text.contains(char::is_alphanumeric)
        })
        .gather();
    runs.sort_cold_fn(|a, b| a.y.total_cmp(&b.y));
    let mut rest = runs.as_mut_slice();
    while let Some(&first) = rest.first() {
        let count = rest
            .partition_point(|run| run.y - first.y <= 0.25 * first.font_size)
            .max(1);
        let (line, remaining) = rest.split_at_mut(count);
        rest = remaining;
        line.sort_cold_fn(|a, b| a.x.total_cmp(&b.x));
        let mut left = line[0];
        for &right in &line[1..] {
            let size = left.font_size.max(right.font_size);
            if left.end_x.min(right.end_x) - right.x > MIN_OVERLAP * size
                && left.text.trim() != right.text.trim()
            {
                return Some((left, right));
            }
            if right.end_x > left.end_x {
                left = right;
            }
        }
    }
    None
}

fn report_page_diagnostics(index: usize, content: &PageContent, diagnostics: &mut Vec<Diagnostic>) {
    if let Some((a, b)) = overlapping_runs(content) {
        diagnostics.push(Diagnostic::warning(
            "W_PDF_LAYOUT_UNCERTAIN",
            say!(
                "Text overlaps on page {} near ({}, {}). The reading order is uncertain.",
                index + 1,
                a.x.max(b.x).round() as i64,
                a.y.round() as i64
            ),
        ));
    }

    if content.skipped_streams > 0 {
        diagnostics.push(Diagnostic::warning(
            STREAM_SKIPPED_DIAGNOSTIC_CODE,
            say!(
                "page {}: the reader skipped {} content stream(s) that did not decode. Reason: {}",
                index + 1,
                content.skipped_streams,
                content.skip_reasons.join("; ")
            ),
        ));
    }
}

fn document_truncated_warning(index: usize, pages_after: usize) -> Diagnostic {
    Diagnostic::warning(
        PAGE_TRUNCATED_DIAGNOSTIC_CODE,
        say!(
            "page {}: the document has more content than the reader work limit; the reader keeps the text before the limit and skips the {} page(s) after it",
            index + 1,
            pages_after
        ),
    )
}

fn cmap_truncated_warning() -> Diagnostic {
    Diagnostic::warning(
        PAGE_TRUNCATED_DIAGNOSTIC_CODE,
        cold!(
            "a font CMap has more entries than the reader work limit; the reader keeps the entries before the limit, so the text of some characters can be missing"
        ),
    )
}

fn page_truncated_warning(index: usize) -> Diagnostic {
    Diagnostic::warning(
        PAGE_TRUNCATED_DIAGNOSTIC_CODE,
        say!(
            "page {}: the page has more content than the limit; the reader keeps the text before the limit",
            index + 1
        ),
    )
}

/// Returns `true` when `trimmed` is solely a bare page number string
/// (for example `1`, `- 1 -`, or `Page 1`).
fn is_bare_page_number_text(trimmed: &str) -> bool {
    if trimmed.is_empty() || trimmed.len() > 24 {
        return false;
    }
    let mut saw_digit = false;
    for tok in trimmed.split_whitespace() {
        let lower = tok.to_ascii_lowercase();
        let stripped = lower.trim_matches(|c: char| {
            matches!(c, '-' | '–' | '—' | '|' | '/' | '(' | ')' | '[' | ']' | '.')
        });
        if !stripped.is_empty() && stripped.chars().all(|c| c.is_ascii_digit()) {
            saw_digit = true;
        } else if stripped.is_empty() || is_name!(lower.as_str(), "page" | "p." | "pp." | "of") {
            continue;
        } else {
            return false;
        }
    }
    saw_digit
}

/// Returns `true` when `run` sits inside the top or bottom 12 percent margin band.
fn in_margin_band(run: &content::TextRun, media_box: [f64; 4]) -> bool {
    let min_y = media_box[1].min(media_box[3]);
    let max_y = media_box[1].max(media_box[3]);
    let height = (max_y - min_y).max(1.0);
    run.y <= min_y + 0.12 * height || run.y >= max_y - 0.12 * height
}

/// Returns `true` when all non-artifact runs sit in the top or bottom margin
/// band and every margin line is solely a bare page number, including
/// multi-run footers such as `"Page"` followed by `"1"`.
fn only_margin_page_numbers(runs: &[&content::TextRun], media_box: [f64; 4]) -> bool {
    if runs.is_empty() || !runs.iter().all(|run| in_margin_band(run, media_box)) {
        return false;
    }
    let runs = runs.iter().copied().enumerate().gather();
    layout::group_lines(runs).iter().all(|(_, _, line)| {
        let mut assembled = String::new();
        let mut spaced = String::new();
        let mut before = None;
        for &(_, run) in line {
            if let Some(before) = before.replace(run) {
                if text::separator(before, run) == text::Separator::Space {
                    assembled.push(' ');
                }
                spaced.push(' ');
            }
            assembled.push_str(&run.text);
            spaced.push_str(run.text.trim());
        }
        is_bare_page_number_text(assembled.trim()) || is_bare_page_number_text(spaced.trim())
    })
}

/// Returns the page facts when a page has images and no extractable body text.
fn scanned_page(index: usize, page: &document::Page, content: &PageContent) -> Option<PdfPageInfo> {
    let non_artifact_runs: Vec<&content::TextRun> = content
        .runs
        .iter()
        .filter(|run| !run.is_artifact && !run.text.trim().is_empty())
        .gather();
    let only_margin_page_num = only_margin_page_numbers(&non_artifact_runs, page.media_box);
    let text_chars: usize = if only_margin_page_num {
        0
    } else {
        non_artifact_runs
            .iter()
            .map(|run| run.text.chars().filter(|c| !c.is_whitespace()).count())
            .sum()
    };
    let total_images = content
        .image_count
        .saturating_add(content.artifact_image_count);
    if text_chars > 0 || total_images == 0 {
        return None;
    }
    let [x0, y0, x1, y1] = page.media_box;
    Some(PdfPageInfo {
        page_number: index + 1,
        width_pt: (x1 - x0).abs(),
        height_pt: (y1 - y0).abs(),
        image_count: total_images,
        text_chars,
    })
}

fn scanned_warning(info: &PdfPageInfo) -> Diagnostic {
    Diagnostic::warning(
        SCANNED_PAGE_DIAGNOSTIC_CODE,
        say!("ScannedPageNeedsOcr: page {} contains images with no extractable text; supply a PdfPageFallback hook for OCR", info.page_number),
    )
    .with_help(
        cold!("The page is possibly a scanned image. Run OCR on the file, or call read_pdf_with_fallback with a PdfPageFallback hook."),
    )
}

/// Puts the blocks of the structure tree and of the other pages in page
/// order. A page that the tree does not cover goes before the first tree
/// block of a later page.
#[inline(never)]
fn merge(tagged: Vec<(Option<usize>, Block)>, pages: Vec<(usize, Vec<Block>)>) -> Vec<Block> {
    let mut out = Vec::new();
    let mut pages = pages.into_iter().peekable();
    for (page, block) in tagged {
        if let Some(page) = page {
            while let Some((_, blocks)) = pages.next_if(|(index, _)| *index < page) {
                out.extend(blocks);
            }
        }
        out.push(block);
    }
    for (_, blocks) in pages {
        out.extend(blocks);
    }
    out
}

/// Removes the title block at the start of the document when it repeats
/// the metadata: the title, then the authors. On a tagged first page, body
/// headings (`Block::Header`) are preserved so a PDF/UA-1 fallback title
/// copied from the first heading never deletes that heading on round-trip.
#[inline(never)]
fn remove_title_block(meta: &Meta, blocks: &mut Vec<Block>, first_page_tagged: bool) {
    let plain = |value: &MetaValue| match value {
        MetaValue::MetaInlines(inlines) => text::plain(inlines),
        _ => String::new(),
    };
    let block_text = |block: &Block| match block {
        Block::Para(inlines) | Block::Plain(inlines) => Some(text::plain(inlines)),
        Block::Header(b) => Some(text::plain(&b.2)),
        _ => None,
    };
    let Some(title) = meta.0.get("title").map(plain) else {
        return;
    };
    if first_page_tagged && matches!(blocks.first(), Some(Block::Header(_))) {
        return;
    }
    if blocks.first().and_then(block_text).as_deref() != Some(title.as_str()) {
        return;
    }
    let authors: Vec<String> = match meta.0.get("author") {
        Some(MetaValue::MetaList(items)) => items.iter().map(plain).gather(),
        _ => Vec::new(),
    };
    let mut count = 1;
    if !authors.is_empty() {
        let joined = authors.join(", ");
        // Each author name can match one block.
        let mut remaining: HashMap<&str, usize> = HashMap::new();
        for author in &authors {
            *remaining.entry(author.as_str()).or_default() += 1;
        }
        while let Some(text) = blocks.get(count).and_then(block_text) {
            if text == joined {
                count += 1;
                break;
            }
            match remaining.get_mut(text.as_str()) {
                Some(left) if *left > 0 => {
                    *left -= 1;
                    count += 1;
                }
                _ => break,
            }
        }
    }
    blocks.drain(..count);
}

fn table_cells(block: &Block) -> usize {
    match block {
        Block::Table(table) => table
            .head
            .rows
            .iter()
            .chain(table.bodies.iter().flat_map(|body| &body.body))
            .chain(&table.foot.rows)
            .map(|row| row.cells.len())
            .sum(),
        _ => 0,
    }
}

fn field(document: &mut Document<'_>, info: &Dict, key: &str) -> Result<Option<String>> {
    Ok(match document.lookup(info, key)? {
        Object::Str(bytes) => {
            let value = text::text_string(&bytes);
            let value = value.trim();
            (!value.is_empty()).then(|| value.to_owned())
        }
        _ => None,
    })
}

/// Reads `/Title`, `/Author`, `/Subject` and `/Keywords` of the document
/// information dictionary.
#[inline(never)]
fn metadata(document: &mut Document<'_>) -> Result<Meta> {
    let mut meta = Meta::default();
    let Some(info) = document.info()? else {
        return Ok(meta);
    };
    let words = |text: &str| MetaValue::MetaInlines(text::words(text));
    let list = |text: &str, separators: &[char]| {
        let names = text.split(separators).map(str::trim);
        MetaValue::MetaList(names.filter(|name| !name.is_empty()).map(words).gather())
    };
    if let Some(title) = field(document, &info, "Title")? {
        meta.0.insert(text_from("title"), words(&title));
    }
    if let Some(author) = field(document, &info, "Author")? {
        meta.0.insert(text_from("author"), list(&author, &[';']));
    }
    if let Some(subject) = field(document, &info, "Subject")? {
        meta.0.insert(text_from("subject"), words(&subject));
    }
    if let Some(keywords) = field(document, &info, "Keywords")? {
        meta.0
            .insert(text_from("keywords"), list(&keywords, &[',', ';']));
    }
    Ok(meta)
}
