//! The embedded PDF engine (ADR 31).
//!
//! The engine writes PDF 1.7 directly from the AST. It needs no TeX
//! installation, so it also works with a sandboxed host. It embeds subsets
//! of the TrueType fonts Arimo and Cousine (metric-compatible with
//! Helvetica and Courier) as CID fonts with Unicode maps, so each script
//! that a font has shows correctly. In native mode, the font packs and the
//! font files that the metadata names extend the fonts.
//!
//! The page content streams are compressed with zlib. JPEG and PNG images
//! go into the file as image objects, and SVG images as vector form
//! XObjects. TeX math is laid out with the embedded fonts and drawn as
//! glyphs, rules and paths. The file is tagged for PDF/UA-1 and by default
//! claims PDF/A-2u: it has a structure tree, marked content, the document
//! language, the sRGB output intent and XMP metadata.

pub(crate) const UA_HELP: crate::messages::Message = note!(
    "Run weavon lint on the source for line numbers. Start headings at H1 without skipping levels, provide alt text for figures, and verify with --pdf-check=pdfua-1."
);

mod fragment;
mod image;
pub(crate) mod image_decode;
mod page_import;
mod pdf;
mod presets;
mod svg;

use weavon_ast::{Block, Inline, Meta, MetaValue, Pandoc};
use weavon_core::shared::{stringify, stringify_blocks, stringify_meta};
use weavon_core::templates::Val;
use weavon_core::{
    CaptionPosition, Context, Diagnostic, HighlightMethod, LoadedFile, Result, WriterOptions,
};
use weavon_font::{Direction, reorder_bidi};
use weavon_highlight::{MAX_THEME_BYTES, Registry, Style as HighlightStyle};
use weavon_scene::{SceneContext as _, SceneDoc};
use weavon_typeset::display::{Artifact, DisplayList, DrawOp, Saved};
use weavon_typeset::font::{self, Font, FontFile, Fonts, Role, ShownText};
use weavon_typeset::layout::{self, DocInfo};
use weavon_typeset::page_size::{parse_length, parse_margin};
use weavon_typeset::source::{self, SourceLayout, use_source};
use weavon_typeset::{css, html, hyphen, inline_html, latex_boundary, render_scene_sections};

pub use fragment::FRAGMENT_ENGINES;
pub use presets::{PdfFallbackMode, PdfPreset, PdfStandard};
pub use weavon_typeset::html::{HtmlCoverage, visit_embedded_html};
pub use weavon_typeset::page_size::PageSize;
pub use weavon_typeset::system_font_covering;

use image::{Image, ImageLimit, ImageStore};

/// Maximum cumulative indirect objects copied across all external prepended/appended PDFs.
const MAX_ASSEMBLY_OBJECTS: usize = 65_536;

/// Maximum byte budget (64 MiB) allowed for external prepended/appended PDFs and standalone compliance checks.
pub const MAX_ASSEMBLY_BYTES: usize = 64 << 20;

/// Default maximum page count of the embedded PDF engine.
pub const DEFAULT_EMBEDDED_MAX_PAGES: usize = layout::DEFAULT_MAX_PAGES;

/// Hard upper bound on the embedded PDF page limit (`-V pdf-max-pages=N`).
pub const MAX_EMBEDDED_MAX_PAGES: usize = layout::MAX_PAGE_LIMIT;

use crate::{PdfResult, pdf_err};

mod options;
mod render_setup;
mod scene_pages;
mod stamps;

pub use options::{
    BatesSpec, EmbeddedPdfOptions, PDF_FALLBACK_DOCUMENT_CODE, embedded_font_meta_text,
};
use options::{
    clean_texts, doc_info, meta_flag, meta_texts, notes_setting, parse_pdf_max_image_mib_val,
    parse_pdf_max_pages_val, translated_notes_title, variable_flag, variable_texts, warn_help,
    warn_help_str,
};
pub use render_setup::{EMBEDDED_FONT_FIELDS, embedded_font_pack_paths, embedded_font_path};
use render_setup::{
    apply_preamble_page, apply_running_texts, apply_sheet_options, apply_source_page,
    check_attachment_standards, check_preamble, document_css, explicit_fonts, first_text,
    load_highlight_style, parse_bates, resolve_fallback, resolve_standards, settings,
};
use stamps::build_page_stamps;

/// Writes a document as PDF with the embedded engine.
///
/// The title block and the PDF metadata come from the `title`, `subtitle`,
/// `author`, `date` and `lang` metadata fields. When
/// [`Context::source_date_epoch`] gives a time, the dates and the file
/// identifier come from that time and the content only, so two runs give
/// the same bytes.
///
/// The function returns an error for invalid options, when the document
/// needs more than `max_pages` pages, when the output is larger than
/// `context.limits.max_output_size`, and when the conversion deadline
/// passes. A raw LaTeX block with commands that the engine cannot typeset
/// gives the diagnostic `W_PDF_UNSUPPORTED_RAW_LATEX`, or with
/// [`PdfFallbackMode::Fragment`] compiles with an external LaTeX engine
/// and imports as a vector figure. [`PdfFallbackMode::Document`] gives an
/// error with the code [`PDF_FALLBACK_DOCUMENT_CODE`] instead.
///
/// The metadata field `pdf-fallback` gives the warning
/// `W_PDF_FALLBACK_UNTRUSTED` and has no effect: only
/// [`EmbeddedPdfOptions::fallback`] and [`Context::trusted_pdf_fallback`]
/// enable an external LaTeX engine. The metadata fields `pdf-preset`,
/// `pdf-standard`, `pdf-css`, `pdf-columns` and `header-includes` (geometry, packages and
/// `\newcommand` macros) apply when the options leave them open. In native
/// mode, `mainfont`, `monofont`, `CJKmainfont` and `pdf-font` paths of
/// `.ttf`, `.otf`, `.ttc` and `.otc` files (with an optional `#N` face index
/// for a collection) and the font packs of the user data directory extend
/// the fonts. A CSS `font-family` list gives each character the first face
/// of the list that has it, then the fallback fonts. A glyph that no font
/// has gives `W_PDF_GLYPH_MISSING`, a script that needs a complex shaper
/// gives `W_PDF_SCRIPT_NEEDS_SHAPER`, and a formula that does not lay out
/// gives `W_PDF_MATH_FALLBACK`.
///
/// In native mode, the raw HTML elements `<div>`, `<p>`, `<figure>`,
/// `<table>`, `<a href>`, `<img>` and `<br>` become document nodes, and
/// another raw HTML tag that the engine does not style gives
/// `W_PDF_RAW_HTML_IGNORED`. Each note goes at the foot of the page of its
/// call. The metadata field or variable `pdf-notes` set to `endnotes`, or
/// its aliases `notes` and `endnotes`, put the notes in one end section,
/// as compat mode always does. A variable replaces a metadata field.
///
/// Images load from the media bag, from `data:` URIs and through the host,
/// with the resource path and `context.limits.max_resource_size`. A
/// sandboxed host gets no network images. An image that does not load, or
/// that is not a baseline or progressive JPEG or a non-interlaced PNG, gives
/// the diagnostic `W_PDF_IMAGE_FALLBACK`, and the PDF shows its alt text.
/// An SVG image becomes a vector form XObject; an SVG feature that the
/// engine does not draw gives `W_SVG_FEATURE_UNSUPPORTED`.
/// The limits are 8192 pixels for each side, 32 MiB of decoded data for
/// each PNG image, 256 MiB of stored image data for each document (or
/// the value of `-V pdf-max-image-mib`), 4096 different images, 4096 image
/// sources that load and 1024 image sources that fail. The `width` and
/// `height` attributes set the image size. An image without them has its
/// natural size at its own resolution, or at 72 dpi.
///
/// ```
/// use weavon_ast::{Block, Inline, Pandoc};
/// use weavon_core::Context;
/// use weavon_pdf::{EmbeddedPdfOptions, write_embedded_pdf};
///
/// let doc = Pandoc {
///     meta: Default::default(),
///     blocks: vec![Block::Para(vec![Inline::Str("Hello".into())])],
/// };
/// let pdf = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut Context::pure())?;
/// assert!(pdf.starts_with(b"%PDF-1.7"));
/// # Ok::<(), weavon_core::Error>(())
/// ```
pub fn write_embedded_pdf(
    doc: &Pandoc,
    options: &EmbeddedPdfOptions,
    context: &mut Context,
) -> Result<Vec<u8>> {
    let lookup = |name: &str| meta_texts(&doc.meta, name);
    let flag = |name: &str| meta_flag(&doc.meta, name);
    let preset = options.preset.or_else(|| {
        lookup("pdf-preset")
            .first()
            .and_then(|text| PdfPreset::parse(text))
    });
    let options = match preset {
        Some(preset) => options.over_preset(preset),
        None => options.clone(),
    };
    let header = header_includes(doc, None);
    let notes = notes_setting(|name| lookup(name).into_iter().next(), flag);
    Ok(render(
        doc,
        &options,
        preset,
        &doc_info(&doc.meta),
        &lookup,
        &flag,
        &header,
        None,
        notes,
        context,
    )?)
}

/// Writes a document as PDF with the embedded engine and settings from the
/// writer options.
///
/// The settings come from the template variables first and then from the
/// metadata: `pdf-preset`, `papersize`, `margin` (or a `margin=` entry of `geometry`),
/// `fontsize`, `pagestyle` (`empty` removes the page numbers), `title`,
/// `subtitle`, `author`, `date` and `lang`. A value that the engine cannot
/// read, for example `fontsize: big`, keeps the default. A value that the
/// engine reads but that is out of range, for example `fontsize: 2pt` or a
/// margin that leaves less than 72 points for the content, returns an error.
/// The `pdf-max-pages` template variable (`-V pdf-max-pages=N`, `1..=10000`)
/// overrides `max_pages` from caller-supplied variables only; document
/// metadata never overrides `max_pages`. In the same way, the
/// `pdf-max-image-mib` template variable (`-V pdf-max-image-mib=N`,
/// `1..=4096`) sets the image bytes that the PDF can store. The default is
/// 256 MiB, and the limit is at most `context.limits.max_output_size`.
/// See [`write_embedded_pdf`] for the errors.
pub fn write_embedded_pdf_from_writer_options(
    doc: &Pandoc,
    writer_options: &WriterOptions,
    context: &mut Context,
) -> Result<Vec<u8>> {
    write_embedded_pdf_from_writer_options_with_assembly(
        doc,
        writer_options,
        Vec::new(),
        Vec::new(),
        context,
    )
}

/// Writes a document as PDF with the embedded engine, settings from the
/// writer options, and caller-supplied external PDF byte buffers to prepend
/// before and append after the generated body pages.
///
/// External PDF bytes are passed explicitly by the caller rather than read
/// from document metadata, preserving sandbox isolation.
pub fn write_embedded_pdf_from_writer_options_with_assembly(
    doc: &Pandoc,
    writer_options: &WriterOptions,
    prepend_pdfs: Vec<Vec<u8>>,
    append_pdfs: Vec<Vec<u8>>,
    context: &mut Context,
) -> Result<Vec<u8>> {
    let all = |name: &str| {
        let variables = variable_texts(writer_options, name);
        if variables.is_empty() {
            meta_texts(&doc.meta, name)
        } else {
            variables
        }
    };
    let first = |name: &str| all(name).into_iter().next();

    let preset = first("pdf-preset").and_then(|text| PdfPreset::parse(&text));
    let mut options = preset.map_or_else(EmbeddedPdfOptions::default, PdfPreset::options);
    options.prepend_pdfs = prepend_pdfs;
    options.append_pdfs = append_pdfs;
    options.table_of_contents = writer_options.table_of_contents;
    options.toc_depth = usize::try_from(writer_options.toc_depth.clamp(1, 6)).unwrap_or(3);
    options.number_sections = writer_options.number_sections;
    options.number_offset = writer_options.number_offset.clone();
    options.table_caption_position = writer_options.table_caption_position;
    options.figure_caption_position = writer_options.figure_caption_position;
    options.list_of_figures = writer_options.list_of_figures;
    options.list_of_tables = writer_options.list_of_tables;
    options.highlight_theme = writer_options.highlight_theme.clone();
    options.syntax_definitions = writer_options.syntax_definitions.clone();
    options.highlight_style = match &writer_options.highlight_method {
        HighlightMethod::None => None,
        HighlightMethod::Idiomatic => Some(
            writer_options
                .highlight_style
                .as_deref()
                .unwrap_or("pygments")
                .to_owned(),
        ),
        HighlightMethod::Style(style) => Some(style.as_str().to_owned()),
        HighlightMethod::Default => writer_options.highlight_style.as_deref().map(str::to_owned),
    };
    let mut explicit_papersize = false;
    if let Some(size_text) = first("papersize") {
        if let Some(size) = PageSize::parse(&size_text) {
            options.page_size = size;
            explicit_papersize = true;
        } else {
            warn_help(
                context,
                "W_PDF_PAPERSIZE_INVALID",
                say!(
                    "The embedded PDF engine does not recognize the papersize '{}' and falls back to Letter.",
                    size_text
                ),
                cold!("Use letter, a4, a3, a5, legal, or two dimensions such as 210mm x 297mm."),
            );
        }
    }
    let mut geometry_margin = None;
    let mut geometry_landscape = false;
    for entry in all("geometry") {
        for part in entry.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            if let Some(margin) = part.strip_prefix("margin=").and_then(parse_margin) {
                if geometry_margin.is_none() {
                    geometry_margin = Some(margin);
                }
            } else if part.eq_ignore_ascii_case("landscape") {
                geometry_landscape = true;
            } else if part.eq_ignore_ascii_case("portrait") {
                geometry_landscape = false;
            } else if !explicit_papersize && let Some(size) = PageSize::parse(part) {
                options.page_size = size;
            }
        }
    }
    if geometry_landscape {
        options.page_size = options.page_size.landscape();
    }
    if let Some(margin) = first("margin")
        .and_then(|text| parse_margin(&text))
        .or(geometry_margin)
    {
        options.margin_pt = margin;
    }
    if let Some(size) = first("fontsize").and_then(|text| parse_length(&text)) {
        options.font_size_pt = size;
    }
    if first("pagestyle").as_deref() == Some("empty") {
        options.page_numbers = false;
    }
    if let Some(watermark) = first("pdf-watermark") {
        options.watermark = Some(watermark);
    }
    if let Some(bates) = first("pdf-bates") {
        options.bates = Some(bates);
    }
    // `pdf-max-pages` is a resource limit, so only caller-supplied template
    // variables (`-V pdf-max-pages=N`) may override it — never document YAML
    // metadata. This preserves sandbox isolation and keeps untrusted documents
    // within the default 1,000-page safety cap.
    if let Some(raw_max_pages) = writer_options.variables.get("pdf-max-pages") {
        options.max_pages = parse_pdf_max_pages_val(raw_max_pages)?;
    }
    let image_mib = writer_options
        .variables
        .get("pdf-max-image-mib")
        .map(parse_pdf_max_image_mib_val)
        .transpose()?;

    let mut info = doc_info(&doc.meta);
    for (name, field) in [
        ("title", &mut info.title),
        ("subtitle", &mut info.subtitle),
        ("date", &mut info.date),
        ("abstract-title", &mut info.abstract_title),
        ("toc-title", &mut info.toc_title),
    ] {
        if let Some(text) = variable_texts(writer_options, name).into_iter().next() {
            *field = Some(text);
        }
    }
    if let Some(abs) = variable_texts(writer_options, "abstract")
        .into_iter()
        .next()
    {
        info.abstract_override = Some(abs);
    }
    let authors = variable_texts(writer_options, "author");
    if !authors.is_empty() {
        info.authors = authors;
    }
    if let Some(lang) = variable_texts(writer_options, "lang").into_iter().next() {
        info.lang = lang;
    }
    let flag =
        |name: &str| variable_flag(writer_options, name).or_else(|| meta_flag(&doc.meta, name));
    let header = header_includes(doc, Some(writer_options));
    let notes = notes_setting(
        |name| variable_texts(writer_options, name).into_iter().next(),
        |name| variable_flag(writer_options, name),
    )
    .or_else(|| {
        notes_setting(
            |name| meta_texts(&doc.meta, name).into_iter().next(),
            |name| meta_flag(&doc.meta, name),
        )
    });
    Ok(render(
        doc, &options, preset, &info, &all, &flag, &header, image_mib, notes, context,
    )?)
}

/// Returns the LaTeX of the `header-includes` variable or metadata field.
fn header_includes(doc: &Pandoc, writer_options: Option<&WriterOptions>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(options) = writer_options {
        let simple = |value: &Val| match value {
            Val::Simple(doc) => Some(doc.render(None)),
            _ => None,
        };
        match options.variables.get("header-includes") {
            Some(Val::List(items)) => out.extend(items.iter().filter_map(simple)),
            Some(value) => out.extend(simple(value)),
            None => {}
        }
    }
    if out.is_empty()
        && let Some(value) = doc.meta.0.get("header-includes")
    {
        latex_boundary::header_texts(value, &mut out);
    }
    out
}

fn configure_highlighting(
    settings: &mut layout::Settings,
    options: &EmbeddedPdfOptions,
    context: &mut Context,
) -> PdfResult<()> {
    settings.highlight_style = load_highlight_style(
        options.highlight_style.as_deref(),
        options.highlight_theme.as_ref(),
        context,
    )?;
    if settings.highlight_style.is_some() && !options.syntax_definitions.is_empty() {
        let mut registry = Registry::embedded().clone();
        registry
            .add_definitions(
                options
                    .syntax_definitions
                    .iter()
                    .map(|file| (file.path.as_str(), &*file.bytes)),
            )
            .map_err(pdf_err)?;
        settings.highlight_registry = Some(registry);
    }
    Ok(())
}

/// Reads the metadata settings of the new features and renders.
#[expect(
    clippy::too_many_arguments,
    reason = "render carries metadata and flag lookups separately"
)]
fn render(
    doc: &Pandoc,
    options: &EmbeddedPdfOptions,
    preset: Option<PdfPreset>,
    info: &DocInfo,
    lookup: &dyn Fn(&str) -> Vec<String>,
    flag: &dyn Fn(&str) -> Option<String>,
    header: &[String],
    image_mib: Option<u64>,
    notes: Option<String>,
    context: &mut Context,
) -> PdfResult<Vec<u8>> {
    let mut options = options.clone();
    let native = context.compat_mode().is_native();
    let (mut standards, explicit_standards) = resolve_standards(&options, lookup, context);
    let has_attachments = !options.prepend_pdfs.is_empty() || !options.append_pdfs.is_empty();
    if has_attachments {
        check_attachment_standards(&mut standards, explicit_standards, context)?;
    }
    let fallback = resolve_fallback(&options, lookup, context);

    let preamble = latex_boundary::preamble(header, doc, options.font_size_pt);
    check_preamble(&preamble, doc, fallback, context)?;
    apply_preamble_page(&mut options, &preamble);

    let css = document_css(&options, lookup, doc, native, context);
    let mut sheet = render_setup::parse_css_sheet(&css, flag, context)?;
    let prepared = if native {
        html::prepare(doc, context)?
    } else {
        html::Prepared::unchanged(doc)
    };
    let doc: &Pandoc = &prepared.doc;
    let scene = scene_pages::source_pages(context, doc, &options, &css, lookup);
    let mut source = SourceLayout::for_context(context, doc, native);
    let word_defaults = source.page.is_some() && preset.is_none();
    if word_defaults {
        apply_source_page(&mut options, &mut sheet.page.default, &mut source, lookup);
    }
    apply_sheet_options(&mut options, &sheet, lookup, flag);
    if source.page.is_some() {
        for diagnostic in source::column_losses(context, options.columns) {
            context.emit_diagnostic(diagnostic);
        }
    }

    let mut settings = settings(&options, &sheet.page.default)?;
    configure_highlighting(&mut settings, &options, context)?;
    settings.heading_break = preset.map_or(0, PdfPreset::heading_break);
    settings.compile_fragments = fallback == PdfFallbackMode::Fragment;
    let pdfa = standards
        .iter()
        .any(|standard| matches!(standard, PdfStandard::A2b | PdfStandard::A2u));
    settings.macros = preamble.macros.clone();
    settings.lang = hyphen::HyphenLang::from_bcp47(&info.lang);
    settings.notes_title = translated_notes_title(&info.lang, context);
    settings.notes = layout::note_placement(notes.as_deref(), native, context);
    settings.dir = flag("dir")
        .as_deref()
        .and_then(css::parse_direction)
        .or(sheet.para.direction)
        .or(sheet.body.direction);
    settings.text_align = preset.map_or(layout::Align::Justify, PdfPreset::text_align);
    settings.hyphens = preset.map_or(hyphen::Hyphens::Auto, PdfPreset::hyphens);
    let default_microtype = preset.is_none_or(PdfPreset::microtype);
    settings.protrusion = default_microtype;
    settings.expansion = default_microtype;
    use_source(&mut settings, source, word_defaults);
    settings.html = prepared.tables;
    settings.apply_typography(&sheet, flag);
    settings.apply_heading_rules(&sheet);
    // Native mode may load the installed font of a CSS family name, so only
    // native mode collects the names.
    let css_families = native.then(|| css::family_names(doc, &sheet));
    let css_families = css_families.unwrap_or_default();
    settings.sheet = sheet;
    apply_running_texts(&mut settings, &options, info);

    // Native mode orders the optional font packs and may find an installed
    // system font for the document's CJK language. Compat mode uses the core
    // faces only, so it never scans.
    let cjk = native
        .then(|| font::document_cjk_lang(doc, &info.lang))
        .flatten();

    let explicit = explicit_fonts(lookup, cjk, native, context);
    let watermark = first_text(options.watermark.as_ref(), lookup, "pdf-watermark");
    let bates_raw = first_text(options.bates.as_ref(), lookup, "pdf-bates");
    let bates = parse_bates(bates_raw.as_deref())?;

    let (mut attachments, attached_pages) = import_attachments(&options, context)?;
    let prepend_pages: usize = attachments.prepend.iter().map(|d| d.pages.len()).sum();
    let append_pages: usize = attachments.append.iter().map(|d| d.pages.len()).sum();
    settings.prepend_pages = prepend_pages;
    settings.append_pages = append_pages;
    settings.has_bates = bates.is_some();
    if has_attachments && bates.is_some() {
        settings.page_numbers = false;
        for doc_in in attachments
            .prepend
            .iter_mut()
            .chain(&mut attachments.append)
        {
            doc_in.strip_bare_pagination_footers();
        }
    }

    let (mut effective_info, suppress_title) = shown_info(doc, info, flag);

    // Only native mode searches the system fonts for the text, so only
    // native mode walks the document for it.
    let marks = [watermark.as_deref(), bates_raw.as_deref()];
    let word = context.scene_arc();
    let word = word.filter(|_| settings.source.page.is_some());
    let shown = scene.as_deref().or(word.as_deref()).map(ShownText::of);
    let mut shown = shown.unwrap_or_default();
    if native {
        let text = collect_document_text(doc, &effective_info, &options, marks);
        shown.text.insert_str(0, &text);
    }
    if word.is_some() && !lookup("mainfont").is_empty() {
        settings.source.use_main_font();
        shown.fonts.clear();
    }
    let mut fonts = Fonts::load_for_text(context, &explicit, cjk, &shown, &css_families)?;
    if let Some(word) = &word {
        settings.source.use_fonts(word, &fonts, context);
    }
    fonts.set_cjk_runs(!font::is_cjk_lang_tag(&info.lang));

    let image_limit = ImageLimit::new(image_mib, context.limits.max_output_size);
    let new_store = || ImageStore::new(pdfa, image_limit, preamble.source.clone());
    let content = (doc, scene.as_deref());
    let (mut rendered, images) = layout_with_font_retry(
        content,
        &effective_info,
        &settings,
        fonts,
        &new_store,
        context,
    )?;
    let total_pages = attached_pages.saturating_add(rendered.pages.len());
    if total_pages > options.max_pages {
        return Err(pdf_err(say!(
            "The assembled PDF has {} pages, exceeding the {}-page limit. Increase the limit with -V pdf-max-pages=N (up to {}) or shorten the document.",
            total_pages,
            options.max_pages,
            MAX_EMBEDDED_MAX_PAGES
        )));
    }

    let stamps = build_page_stamps(
        &mut rendered,
        &attachments,
        watermark.as_deref(),
        bates.as_ref(),
    )?;
    rendered.fonts.report(context);

    let stamp = document_stamp(context);
    let profile = profile_of(&standards);
    if !suppress_title && !effective_info.title.as_deref().is_some_and(has_xml_text) {
        if profile.ua || profile.archive == Some('U') {
            effective_info.title = Some(fallback_title(&doc.blocks));
        } else if has_attachments && let Some(heading_title) = first_heading_title(&doc.blocks) {
            effective_info.title = Some(heading_title);
        }
    }
    let file = pdf::assemble(
        &rendered,
        &images,
        &effective_info,
        &stamp,
        profile,
        &attachments,
        &stamps,
        settings.threads,
        context,
    )?;

    let next_profile =
        verify_profile(&file, profile, explicit_standards, has_attachments, context)?;
    if next_profile != profile {
        let mut scratch = controlled_by(context);
        scratch.set_conversion_limits(context.conversion_limits());
        let file = pdf::assemble(
            &rendered,
            &images,
            &effective_info,
            &stamp,
            next_profile,
            &attachments,
            &stamps,
            settings.threads,
            &mut scratch,
        )?;
        return Ok(file.bytes);
    }
    Ok(file.bytes)
}

fn shown_info(
    doc: &Pandoc,
    info: &DocInfo,
    flag: &dyn Fn(&str) -> Option<String>,
) -> (DocInfo, bool) {
    let suppressed = flag("weavon-suppress-title")
        .as_deref()
        .and_then(css::parse_bool_flag)
        == Some(true);
    let empty = doc.meta.0.contains_key("title") && info.title.is_none();
    let mut shown = info.clone();
    if suppressed {
        shown.title = None;
    }
    let hides_title = suppressed || empty;
    (shown, hides_title)
}

fn import_attachments(
    options: &EmbeddedPdfOptions,
    context: &mut Context,
) -> PdfResult<(pdf::AssemblyDocs, usize)> {
    let mut attachments = pdf::AssemblyDocs::default();
    let max_import_bytes = usize::try_from(context.limits.max_input_size)
        .unwrap_or(MAX_ASSEMBLY_BYTES)
        .min(MAX_ASSEMBLY_BYTES);
    let mut remaining_raw_bytes = max_import_bytes;
    let mut remaining_import_bytes = max_import_bytes;
    let mut remaining_objects = MAX_ASSEMBLY_OBJECTS;
    let mut attached_pages = 0usize;
    for (kind, list, target) in [
        ("prepended", &options.prepend_pdfs, &mut attachments.prepend),
        ("appended", &options.append_pdfs, &mut attachments.append),
    ] {
        for (index, pdf_bytes) in list.iter().enumerate() {
            context.check_deadline()?;
            if pdf_bytes.len() > remaining_raw_bytes {
                return Err(pdf_err(say!(
                    "The {} PDF #{} exceeds the {}-byte cumulative assembly import limit.",
                    kind,
                    index + 1,
                    max_import_bytes
                )));
            }
            remaining_raw_bytes = remaining_raw_bytes.saturating_sub(pdf_bytes.len());
            let remaining_pages = options.max_pages.saturating_sub(attached_pages);
            if remaining_pages == 0 {
                return Err(pdf_err(say!(
                    "The assembled PDF exceeds the {}-page limit. Increase the limit with -V pdf-max-pages=N (up to {}) or shorten the document.",
                    options.max_pages,
                    MAX_EMBEDDED_MAX_PAGES
                )));
            }
            if remaining_objects == 0 {
                return Err(pdf_err(say!(
                    "The assembled PDF exceeds the {}-object import limit.",
                    MAX_ASSEMBLY_OBJECTS
                )));
            }
            let imported = page_import::import_all_pages(
                pdf_bytes,
                remaining_pages,
                remaining_objects,
                remaining_import_bytes,
            )
            .map_err(|reason| {
                pdf_err(say!(
                    "Cannot import {} PDF #{}: {}.",
                    kind,
                    index + 1,
                    reason
                ))
            })?;
            attached_pages = attached_pages.saturating_add(imported.pages.len());
            remaining_objects = remaining_objects.saturating_sub(imported.objects.len());
            remaining_import_bytes = remaining_import_bytes.saturating_sub(imported.bytes_used);
            target.push(imported);
        }
    }
    Ok((attachments, attached_pages))
}

/// A CFF face that the PDF cannot embed leaves the font set, and the
/// layout runs again: the text then uses the next face of its fallback
/// chain. The diagnostics of the earlier layout go, as the next layout
/// gives them again.
fn layout_with_font_retry(
    (doc, scene): (&Pandoc, Option<&SceneDoc>),
    effective_info: &DocInfo,
    settings: &layout::Settings,
    mut fonts: Fonts,
    new_store: &dyn Fn() -> ImageStore,
    context: &mut Context,
) -> PdfResult<(layout::Rendered, Vec<Image>)> {
    let before_layout = context.diagnostics().len();
    let mut unusable = Vec::new();
    let output_limit = usize::try_from(context.limits.max_output_size).unwrap_or(usize::MAX);
    let laid_out = loop {
        context.check_deadline()?;
        let mut store = new_store();
        let mut rendered = match scene {
            Some(scene) => render_scene_sections(
                scene,
                doc,
                fonts,
                pdf::PAGE_CANVAS,
                &mut store,
                settings.max_pages,
                context,
            )?,
            None => layout::render(
                doc,
                effective_info,
                settings,
                fonts,
                settings.canvas(pdf::PAGE_CANVAS),
                &mut store,
                context,
            )?,
        };
        let mut images = store.into_images();
        let budget = rendered.pages.iter().fold(output_limit, |left, page| {
            left.saturating_sub(page.byte_len())
        });
        svg::write_content_streams(&mut images, &mut rendered.fonts, budget, context)?;
        let Some((face, error)) = pdf::unusable_face(&rendered.fonts) else {
            break (rendered, images);
        };
        context.truncate_diagnostics(before_layout);
        unusable.push(
            Diagnostic::warning(
                "W_PDF_FONT_DAMAGED",
                say!("The embedded PDF engine cannot embed the font {} ({}). The text uses the other fonts.", face.postscript_name().unwrap_or_else(|| cold!("without a name")), error),
            )
            .with_help(cold!("Repair the font file, or use a different font.")),
        );
        fonts = rendered.fonts.without(&face)?;
    };
    unusable
        .into_iter()
        .for_each(|diagnostic| context.emit_diagnostic(diagnostic));
    Ok(laid_out)
}

fn document_stamp(context: &mut Context) -> pdf::Stamp {
    match context.source_date_epoch() {
        Some(seconds) => pdf::Stamp {
            seconds,
            id_seed: seconds.to_string().into_bytes(),
        },
        None => {
            let time = context.host().current_time();
            pdf::Stamp {
                seconds: time.unix_seconds,
                id_seed: format!("{}.{:09}", time.unix_seconds, time.nanoseconds).into_bytes(),
            }
        }
    }
}

fn profile_of(standards: &[PdfStandard]) -> pdf::Profile {
    let archive = if standards.contains(&PdfStandard::A2u) {
        Some('U')
    } else if standards.contains(&PdfStandard::A2b) {
        Some('B')
    } else {
        None
    };
    pdf::Profile {
        archive,
        ua: standards.contains(&PdfStandard::Ua1),
    }
}

fn controlled_by(parent: &Context) -> Context {
    let mut context = Context::pure();
    context.set_deadline(parent.deadline());
    context.set_cancel_token(parent.cancel_token().cloned());
    context
}

fn verify_profile(
    file: &pdf::Assembled,
    profile: pdf::Profile,
    explicit_standards: bool,
    has_attachments: bool,
    context: &mut Context,
) -> PdfResult<pdf::Profile> {
    let checker = controlled_by(context);
    let check =
        |standard| crate::compliance::check_pdf_compliance_in(&file.bytes, standard, &checker);
    let mut next_profile = profile;
    debug_assert!(
        !file.proves_ua
            || check(crate::ComplianceStandard::PdfUa1).is_ok_and(|report| report.passed)
            || context.check_deadline().is_err(),
        "the writer claims PDF/UA-1 for a file that does not pass the checks"
    );
    if profile.ua && !file.proves_ua {
        let report = check(crate::ComplianceStandard::PdfUa1)?;
        if !report.passed {
            next_profile.ua = false;
            if explicit_standards {
                let reasons: Vec<String> = report
                    .checks
                    .iter()
                    .filter(|c| !c.passed)
                    .map(|c| weavon_ast::join_text!(c.id, ": ", c.message))
                    .collect();
                warn_help(
                    context,
                    "W_PDF_UA_NONCOMPLIANT",
                    say!(
                        "The document does not satisfy PDF/UA-1 checks ({}); omitting the PDF/UA-1 claim from XMP metadata.",
                        reasons.join("; ")
                    ),
                    UA_HELP.text(),
                );
            }
        }
    }
    if has_attachments && let Some(level) = profile.archive {
        let std = if level == 'B' {
            crate::ComplianceStandard::PdfA2b
        } else {
            crate::ComplianceStandard::PdfA2u
        };
        let report = check(std)?;
        if !report.passed {
            let reasons: Vec<String> = report
                .checks
                .iter()
                .filter(|c| !c.passed)
                .map(|c| weavon_ast::join_text!(c.id, ": ", c.message))
                .collect();
            let detail = reasons.join("; ");
            if explicit_standards {
                let message = say!(
                    "Cannot claim {} on assembled PDF (--pdf-prepend/--pdf-append): imported pages fail compliance checks ({}).",
                    std.as_str(),
                    detail
                );
                context.emit_diagnostic(Diagnostic::error(
                    "E_PDF_PDFA_ATTACHMENT_NONCOMPLIANT",
                    message.clone(),
                ));
                return Err(pdf_err(message));
            }
            next_profile.archive = None;
            warn_help(
                context,
                "W_PDF_ASSEMBLY_NON_PDFA",
                say!(
                    "Omitting the {} compliance claim on assembled PDF because imported pages fail PDF/A checks ({}).",
                    std.as_str(),
                    detail
                ),
                cold!("Use PDF/A-2u compliant input PDFs or pass --pdf-standard=none."),
            );
        }
    }
    Ok(next_profile)
}

/// Collects all visible text strings from the AST, document metadata, headers,
/// footers, watermarks, and Bates stamps so the font loader can resolve
/// multi-script system fallback faces on demand for uncovered grapheme clusters.
/// The font search needs each cluster and each run of CJK text one time, so an
/// ASCII text that adds none of them is not in the result.
fn collect_document_text(
    doc: &Pandoc,
    info: &DocInfo,
    options: &EmbeddedPdfOptions,
    [watermark, bates]: [Option<&str>; 2],
) -> String {
    use weavon_ast::walk::{Visitor, query};
    #[derive(Default)]
    struct Collector {
        out: String,
        seen_ascii: u128,
        cjk_run_ended: bool,
    }
    impl Collector {
        fn push(&mut self, text: &str) {
            if text.is_empty() {
                return;
            }
            let ascii = text.bytes().try_fold(0, |set: u128, byte| {
                Some(set | 1_u128.checked_shl(byte.into())?)
            });
            if self.cjk_run_ended && ascii.is_some_and(|set| set & !self.seen_ascii == 0) {
                return;
            }
            self.seen_ascii |= ascii.unwrap_or(0);
            self.cjk_run_ended =
                ascii.is_some() && (self.cjk_run_ended || text.contains(char::is_alphabetic));
            if !self.out.is_empty() {
                self.out.push(' ');
            }
            self.out.push_str(text);
        }
    }
    impl Visitor for Collector {
        fn inline(&mut self, inline: &weavon_ast::Inline) {
            match inline {
                weavon_ast::Inline::Str(text) => self.push(text.as_str()),
                weavon_ast::Inline::Code(content) => self.push(content.1.as_str()),
                weavon_ast::Inline::Math(_, text) => self.push(text.as_str()),
                _ => {}
            }
        }
        fn block(&mut self, block: &Block) {
            if let Block::CodeBlock(content) = block {
                self.push(content.1.as_str());
            }
        }
    }
    let mut collector = Collector::default();
    for text in [
        info.title.as_deref(),
        info.subtitle.as_deref(),
        info.date.as_deref(),
        info.abstract_override.as_deref(),
        info.abstract_title.as_deref(),
        info.toc_title.as_deref(),
        options.header_left.as_deref(),
        options.header_right.as_deref(),
        options.footer_left.as_deref(),
        options.footer_right.as_deref(),
        watermark,
        bates,
    ]
    .into_iter()
    .flatten()
    {
        collector.push(text);
    }
    for author in &info.authors {
        collector.push(author);
    }
    query(doc, &mut collector);
    collector.out
}

/// Returns `true` when `text` still has non-whitespace content after XML 1.0
/// control-character stripping.
fn has_xml_text(text: &str) -> bool {
    text.chars()
        .any(|c| !c.is_whitespace() && !c.is_control() && !matches!(c, '\u{FFFE}' | '\u{FFFF}'))
}

/// Returns the text of the first heading with XML-valid text, if any.
fn first_heading_title(blocks: &[Block]) -> Option<String> {
    blocks.iter().find_map(|block| match block {
        Block::Header(header) => clean_texts(vec![stringify(&header.2).into_string()])
            .into_iter()
            .find(|title| has_xml_text(title)),
        _ => None,
    })
}

/// Returns the text of the first heading with XML-valid text, or `Untitled`.
fn fallback_title(blocks: &[Block]) -> String {
    first_heading_title(blocks).unwrap_or_else(|| "Untitled".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_font_meta_text_preserves_windows_backslashes_from_yaml() {
        use weavon_ast::Format;

        let value = MetaValue::MetaInlines(vec![
            Inline::Str("C:".into()),
            Inline::RawInline(Box::new((Format("tex".into()), "\\Users".into()))),
            Inline::RawInline(Box::new((Format("tex".into()), "\\Temp".into()))),
            Inline::RawInline(Box::new((Format("tex".into()), "\\synthetic".into()))),
            Inline::Str(".ttf".into()),
        ]);
        assert_eq!(
            embedded_font_meta_text(&value),
            r"C:\Users\Temp\synthetic.ttf"
        );
    }

    #[test]
    fn document_text_has_no_repeated_ascii_words_outside_cjk_runs() {
        let words = [
            "Text", "text", "\u{4e2d}", "1", "1", "\u{6587}", "ex", "t", "3",
        ];
        let inlines = words.into_iter().map(|word| Inline::Str(word.into()));
        let doc = Pandoc {
            blocks: vec![Block::Para(inlines.collect())],
            ..Pandoc::default()
        };
        let options = EmbeddedPdfOptions::default();
        let text = collect_document_text(&doc, &DocInfo::default(), &options, [None; 2]);
        assert_eq!(text, "Text \u{4e2d} 1 1 \u{6587} ex 3");
    }
}
