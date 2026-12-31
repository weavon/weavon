use super::*;
use std::path::{Path, PathBuf};
use weavon_archive::gather::one;
use weavon_highlight::{MAX_THEME_BYTES, Registry, Style as HighlightStyle};
use weavon_typeset::source::FirstSectionPage;

/// Returns `true` for a path of a TrueType or OpenType font file.
/// The template variables and metadata fields that name font files for the
/// embedded engine, in the order of the fallback chain: `mainfont` (the
/// main face; a collection also gives its bold face), `monofont` (the
/// monospaced face), `CJKmainfont` and `pdf-font` (fallback faces).
pub const EMBEDDED_FONT_FIELDS: [&str; 4] = ["mainfont", "monofont", "CJKmainfont", "pdf-font"];

/// The font file extensions that the embedded engine reads.
pub(super) const FONT_EXTENSIONS: [&str; 4] = [".ttf", ".otf", ".ttc", ".otc"];

/// Reads a font file value: a path that ends with `.ttf`, `.otf`, `.ttc`
/// or `.otc` (in any case), and for a collection an optional `#N` face
/// index, for example `msyh.ttc#1`. A value without such an extension, for
/// example the font name `Noto Serif`, is not a file.
pub(super) fn font_file(value: &str) -> Option<FontFile> {
    let is_font = |path: &str| {
        let lower = path.to_ascii_lowercase();
        FONT_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
    };
    if let Some((path, index)) = value.rsplit_once('#')
        && !index.is_empty()
        && index.len() <= 5
        && index.bytes().all(|b| b.is_ascii_digit())
        && is_font(path)
        && let Ok(index) = index.parse()
    {
        return Some(FontFile {
            path: path.to_owned(),
            index: Some(index),
            lang: None,
        });
    }
    is_font(value).then(|| FontFile {
        path: value.to_owned(),
        index: None,
        lang: None,
    })
}

/// Returns the path of the font file that a value of one of
/// [`EMBEDDED_FONT_FIELDS`] names, as the embedded engine reads it: the
/// spaces are normalized and a `#N` face index is removed. Returns `None`
/// for a value that is not a font file, for example a font name.
///
/// A host that limits file access, such as the `--sandbox` host of the
/// command line, uses this function to permit the font files that the
/// caller names.
///
/// ```
/// use weavon_pdf::embedded_font_path;
///
/// assert_eq!(embedded_font_path("/fonts/msyh.ttc#1").as_deref(), Some("/fonts/msyh.ttc"));
/// assert_eq!(embedded_font_path("Noto Serif"), None);
/// ```
pub fn embedded_font_path(value: &str) -> Option<String> {
    let clean = clean_texts(one(value.to_owned())).into_iter().next()?;
    font_file(&clean).map(|file| file.path)
}

/// Returns the paths of the font packs that the embedded engine reads from
/// the user data folder (`<dir>/fonts/<pack>`), in fallback order.
pub fn embedded_font_pack_paths(user_data_dir: &str) -> Vec<String> {
    font::font_pack_paths(user_data_dir)
}

#[inline(never)]
pub(super) fn settings(
    options: &EmbeddedPdfOptions,
    default_page: &css::PageRule,
) -> PdfResult<layout::Settings> {
    let invalid = |message: &str| Err(pdf_err(message));
    let (width, height) = options.page_size.dimensions();
    let in_range =
        |value: f64, low: f64, high: f64| value.is_finite() && (low..=high).contains(&value);
    if !in_range(width, 72.0, 14_400.0) || !in_range(height, 72.0, 14_400.0) {
        return invalid(cold!(
            "The page width and height must be from 72 to 14400 points."
        ));
    }
    let margin = options.margin_pt;
    if !margin.is_finite() || margin < 0.0 {
        return invalid(cold!(
            "The margins must leave at least 72 points of width and height for the content."
        ));
    }
    let top = default_page.margin_top.unwrap_or(margin);
    let right = default_page.margin_right.unwrap_or(margin);
    let bottom = default_page.margin_bottom.unwrap_or(margin);
    let left = default_page.margin_left.unwrap_or(margin);
    if !top.is_finite()
        || !right.is_finite()
        || !bottom.is_finite()
        || !left.is_finite()
        || top < 0.0
        || right < 0.0
        || bottom < 0.0
        || left < 0.0
        || width - left - right < 72.0
        || height - top - bottom < 72.0
    {
        return invalid(cold!(
            "The margins must leave at least 72 points of width and height for the content."
        ));
    }
    if !in_range(options.font_size_pt, 4.0, 96.0) {
        return invalid(cold!("The font size must be from 4 to 96 points."));
    }
    if !in_range(options.line_height, 1.0, 3.0) {
        return invalid(cold!("The line height must be from 1.0 to 3.0."));
    }
    if !(1..=MAX_EMBEDDED_MAX_PAGES).contains(&options.max_pages) {
        return Err(pdf_err(say!(
            "The page limit must be from 1 to {}.",
            MAX_EMBEDDED_MAX_PAGES
        )));
    }
    if !(1..=6).contains(&options.columns) {
        return invalid(cold!("The column count must be from 1 to 6."));
    }
    Ok(layout::Settings {
        width,
        height,
        margin,
        font_size: options.font_size_pt,
        line_height: options.line_height,
        page_numbers: options.page_numbers,
        max_pages: options.max_pages,
        columns: options.columns,
        headings: layout::HeadingStyle::defaults(options.font_size_pt),
        table_of_contents: options.table_of_contents,
        toc_depth: options.toc_depth.clamp(1, 6),
        number_sections: options.number_sections,
        number_offset: options.number_offset.clone(),
        table_caption_position: options.table_caption_position,
        figure_caption_position: options.figure_caption_position,
        list_of_figures: options.list_of_figures,
        list_of_tables: options.list_of_tables,
        threads: options.thread_count(),
        ..layout::Settings::default()
    })
}

/// Resolves the requested highlight style name or KDE `.theme` JSON file.
#[inline(never)]
fn load_highlight_style(
    name: Option<&str>,
    preloaded: Option<&LoadedFile>,
    context: &mut Context,
) -> PdfResult<Option<HighlightStyle>> {
    let Some(raw) = name else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    if trimmed.eq_ignore_ascii_case("default") || trimmed.eq_ignore_ascii_case("idiomatic") {
        return Ok(HighlightStyle::builtin("pygments"));
    }
    if let Some(style) = HighlightStyle::builtin(trimmed) {
        return Ok(Some(style));
    }
    let owned;
    let bytes: &[u8] = if let Some(file) = preloaded
        && file.path == trimmed
    {
        &file.bytes
    } else {
        owned = context
            .read_file_limited(trimmed, MAX_THEME_BYTES)
            .map_err(|_| pdf_err(say!("Could not read highlighting theme {}.", trimmed)))?;
        &owned
    };
    let text = std::str::from_utf8(bytes)
        .map_err(|_| pdf_err(say!("Could not read highlighting theme {}.", trimmed)))?;
    HighlightStyle::from_json(text)
        .map(Some)
        .map_err(|_| pdf_err(say!("Could not read highlighting theme {}.", trimmed)))
}

#[inline(never)]
pub(super) fn resolve_standards(
    options: &EmbeddedPdfOptions,
    lookup: &dyn Fn(&str) -> Vec<String>,
    context: &mut Context,
) -> (Vec<PdfStandard>, bool) {
    match &options.standards {
        Some(standards) => (standards.clone(), true),
        None => {
            let names = lookup("pdf-standard");
            let parsed: Vec<PdfStandard> = names
                .iter()
                .flat_map(|text| text.split([',', ' ']).map(str::to_owned).gather())
                .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case("none"))
                .filter_map(|name| {
                    let standard = PdfStandard::parse(&name);
                    if standard.is_none() {
                        warn_help(
                            context,
                            "W_PDF_STANDARD_UNSUPPORTED",
                            say!(
                                "The embedded PDF engine does not support the standard {}.",
                                name
                            ),
                            cold!("Use pdfa-2b, pdfa-2u or pdfua-1."),
                        );
                    }
                    standard
                })
                .collect();
            if names.is_empty() {
                (PdfStandard::defaults(), false)
            } else {
                (parsed, true)
            }
        }
    }
}

pub(super) fn check_attachment_standards(
    standards: &mut Vec<PdfStandard>,
    explicit_standards: bool,
    context: &mut Context,
) -> PdfResult<()> {
    if explicit_standards && standards.contains(&PdfStandard::Ua1) {
        return Err(pdf_err(cold!(
            "PDF/UA-1 (--pdf-standard=pdfua-1) cannot be combined with --pdf-prepend or --pdf-append because imported pages do not preserve full /StructTreeRoot and /ParentTree remapping."
        )));
    }
    if !explicit_standards {
        // Do not emit an invalid PDF/UA-1 claim when external pages are assembled.
        standards.retain(|std| *std != PdfStandard::Ua1);
    }
    warn_help_str(
        context,
        "W_PDF_ASSEMBLY_UNTAGGED",
        cold!(
            "PDF/UA-1 structure tags are omitted on assembled PDFs (--pdf-prepend/--pdf-append) because imported pages do not preserve full /StructTreeRoot remapping."
        ),
        cold!("Remove --pdf-prepend/--pdf-append when a tagged PDF/UA-1 document is required."),
    );
    Ok(())
}

pub(super) fn resolve_fallback(
    options: &EmbeddedPdfOptions,
    lookup: &dyn Fn(&str) -> Vec<String>,
    context: &mut Context,
) -> PdfFallbackMode {
    options
        .fallback
        .or_else(|| {
            context
                .trusted_pdf_fallback()
                .and_then(PdfFallbackMode::parse)
        })
        .unwrap_or_else(|| {
            if !lookup("pdf-fallback").is_empty() {
                warn_help_str(
                    context,
                    "W_PDF_FALLBACK_UNTRUSTED",
                    cold!("Document metadata cannot enable the external LaTeX fallback, so the engine ignores pdf-fallback."),
                    cold!("Use --pdf-fallback=fragment or --pdf-fallback=document, or set pdf-fallback in a weavon.yaml that you trust with 'weavon trust'."),
                );
            }
            PdfFallbackMode::Off
        })
}

#[inline(never)]
pub(super) fn check_preamble(
    preamble: &latex_boundary::Preamble,
    doc: &Pandoc,
    fallback: PdfFallbackMode,
    context: &mut Context,
) -> PdfResult<()> {
    for name in &preamble.unsupported {
        warn_help(
            context,
            "W_PDF_LATEX_PACKAGE_UNSUPPORTED",
            say!(
                "The embedded PDF engine does not support the LaTeX package {} and skips it.",
                name
            ),
            cold!(
                "Use --pdf-fallback=document or an external engine, for example --pdf-engine=lualatex."
            ),
        );
    }
    if fallback == PdfFallbackMode::Document && latex_boundary::needs_engine(doc, preamble) {
        warn_help_str(
            context,
            "W_PDF_FALLBACK_DOCUMENT",
            cold!(
                "The document has raw LaTeX that the embedded PDF engine cannot typeset, so it needs an external LaTeX engine."
            ),
            cold!("Convert the document with --pdf-engine=lualatex, xelatex or pdflatex."),
        );
        return Err(pdf_err(say!(
            "{}: the document needs an external LaTeX engine.",
            PDF_FALLBACK_DOCUMENT_CODE
        )));
    }
    Ok(())
}

pub(super) fn apply_preamble_page(
    options: &mut EmbeddedPdfOptions,
    preamble: &latex_boundary::Preamble,
) {
    let defaults = EmbeddedPdfOptions::default();
    if options.margin_pt == defaults.margin_pt
        && let Some(margin) = preamble.margin
    {
        options.margin_pt = margin;
    }
    if options.page_size == defaults.page_size
        && let Some(size) = preamble.page_size
    {
        options.page_size = size;
    }
    if preamble.landscape {
        options.page_size = options.page_size.landscape();
    }
}

#[inline(never)]
fn read_style_sheet(path: &str, context: &mut Context) -> Option<Vec<u8>> {
    let working_folder = ["", "."];
    let mut files: Vec<PathBuf> = context
        .state
        .resource_path
        .iter()
        .filter(|folder| !working_folder.contains(&folder.as_str()))
        .map(|folder| Path::new(folder.as_str()).join(path))
        .gather();
    let sources = context.source_map();
    let input = sources.file_id(0).and_then(|id| sources.file_name(id));
    files.put_all(input.map(|name| Path::new(name).with_file_name(path)));
    files.push(PathBuf::from(path));
    for file in &files {
        let file = file.strip_prefix(".").unwrap_or(file);
        if let Some(file) = file.to_str()
            && let Ok(bytes) = context.read_file_limited(file, 1 << 20)
        {
            return Some(bytes);
        }
    }
    None
}

#[inline(never)]
pub(super) fn apply_source_page(
    options: &mut EmbeddedPdfOptions,
    rule: &mut css::PageRule,
    source: &mut SourceLayout,
    lookup: &dyn Fn(&str) -> Vec<String>,
) {
    let Some(page) = source.page.filter(FirstSectionPage::fits) else {
        return;
    };
    let set = |name: &str| !lookup(name).is_empty();
    let css_page = rule.size.is_some()
        || rule.margin_top.is_some()
        || rule.margin_right.is_some()
        || rule.margin_bottom.is_some()
        || rule.margin_left.is_some();
    if !set("papersize") && !set("geometry") && !set("margin") && !css_page {
        options.page_size = PageSize::Custom {
            width_pt: page.width,
            height_pt: page.height,
        };
        rule.margin_top = Some(page.top);
        rule.margin_right = Some(page.right);
        rule.margin_bottom = Some(page.bottom);
        rule.margin_left = Some(page.left);
        source.has_section_pages = true;
    }
    if options.columns == 1 {
        options.columns = page.columns;
    }
    if !page.has_page_field && !set("pagestyle") {
        options.page_numbers = false;
    }
    let options_text = [
        &options.header_left,
        &options.header_right,
        &options.footer_left,
        &options.footer_right,
    ];
    if options_text.iter().all(|text| text.is_none())
        && !set("pagestyle")
        && rule.boxes.iter().all(Option::is_none)
    {
        rule.boxes.clone_from(&source.running);
    }
    if !set("fontsize")
        && let Some(size) = source
            .body_size()
            .filter(|size| (4.0..=96.0).contains(size))
    {
        options.font_size_pt = size;
    }
    options.line_height = source.body_line_height();
}

/// One collected CSS block with an optional HTML `media` attribute.
pub(super) struct OwnedStyleBlock {
    pub(super) media: Option<String>,
    pub(super) css: String,
}

/// Collected document CSS blocks and optional explicit caller CSS override.
pub(super) struct DocumentCss {
    pub(super) document: Vec<OwnedStyleBlock>,
    pub(super) document_truncated: bool,
    pub(super) explicit: Option<String>,
}

impl DocumentCss {
    pub(super) fn has_any(&self) -> bool {
        !self.document.is_empty() || self.explicit.is_some()
    }
}

#[inline(never)]
pub(super) fn document_css_blocks(
    options: &EmbeddedPdfOptions,
    lookup: &dyn Fn(&str) -> Vec<String>,
    doc: &Pandoc,
    native: bool,
    context: &mut Context,
) -> DocumentCss {
    let mut document = Vec::new();
    let mut document_truncated = false;
    if native {
        document_truncated |= context.html_head_styles_truncated();
        for (media, css) in context.html_head_styles() {
            if !css.trim().is_empty() {
                document.push(OwnedStyleBlock {
                    media: media.as_ref().map(|m| m.as_str().to_owned()),
                    css: css.as_str().to_owned(),
                });
            }
        }
    }
    let (raw_blocks, raw_truncated) = html::extract_style_blocks(doc);
    document_truncated |= raw_truncated;
    for (media, css) in raw_blocks {
        if !css.trim().is_empty() {
            document.push(OwnedStyleBlock { media, css });
        }
    }
    let mut explicit = options
        .css
        .clone()
        .or_else(|| lookup("pdf-css").into_iter().next())
        .unwrap_or_default();
    if native && !explicit.contains('{') && explicit.trim().to_ascii_lowercase().ends_with(".css") {
        let path = explicit.trim().to_owned();
        explicit = match read_style_sheet(&path, context) {
            Some(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            None => {
                context.emit_diagnostic(Diagnostic::warning(
                    "W_PDF_CSS_UNAVAILABLE",
                    say!(
                        "The embedded PDF engine cannot read the style sheet {}.",
                        path
                    ),
                ));
                String::new()
            }
        };
    }
    let explicit = (!explicit.trim().is_empty()).then_some(explicit);
    DocumentCss {
        document,
        document_truncated,
        explicit,
    }
}

#[inline(never)]
pub(super) fn apply_sheet_options(
    options: &mut EmbeddedPdfOptions,
    sheet: &css::Sheet,
    lookup: &dyn Fn(&str) -> Vec<String>,
    flag: &dyn Fn(&str) -> Option<String>,
) {
    if let Some(size) = sheet.page_size {
        let (w, h) = size.dimensions();
        if w.is_finite()
            && (72.0..=14_400.0).contains(&w)
            && h.is_finite()
            && (72.0..=14_400.0).contains(&h)
        {
            options.page_size = size;
        }
    }
    if let Some(size) = sheet.body.font_size {
        options.font_size_pt = size.resolve(options.font_size_pt);
    }
    if let Some(height) = sheet.body.line_height {
        options.line_height = height;
    }
    if let Some(columns) = sheet.body.columns {
        options.columns = columns;
    }
    if let Some(columns) = lookup("pdf-columns")
        .into_iter()
        .chain(lookup("columns"))
        .find_map(|text| text.trim().parse::<usize>().ok())
    {
        options.columns = columns;
    }

    if !options.table_of_contents
        && flag("toc")
            .or_else(|| flag("table-of-contents"))
            .and_then(|v| css::parse_bool_flag(&v))
            == Some(true)
    {
        options.table_of_contents = true;
    }
    if !options.number_sections
        && flag("numbersections")
            .or_else(|| flag("number-sections"))
            .and_then(|v| css::parse_bool_flag(&v))
            == Some(true)
    {
        options.number_sections = true;
    }
    if let Some(depth) = lookup("toc-depth")
        .into_iter()
        .find_map(|text| text.trim().parse::<usize>().ok())
    {
        options.toc_depth = depth.clamp(1, 6);
    }
}

#[inline(never)]
pub(super) fn explicit_fonts(
    lookup: &dyn Fn(&str) -> Vec<String>,
    cjk: Option<font::CjkLang>,
    native: bool,
    context: &mut Context,
) -> Vec<(Role, FontFile)> {
    let mut explicit = Vec::new();
    for name in EMBEDDED_FONT_FIELDS {
        let role = match name {
            "mainfont" => Role::Main,
            "monofont" => Role::Mono,
            _ => Role::Fallback,
        };
        let inherit_cjk_lang = name == "CJKmainfont";
        for value in lookup(name) {
            if let Some(mut file) = font_file(&value) {
                if inherit_cjk_lang && file.index.is_none() && file.lang.is_none() {
                    file.lang = cjk;
                }
                explicit.push((role, file));
            } else if value.contains('/') || value.contains('\\') || value.starts_with('.') {
                explicit.push((
                    role,
                    FontFile {
                        path: value,
                        index: None,
                        lang: if inherit_cjk_lang { cjk } else { None },
                    },
                ));
            } else if font::is_bundled_core_family(role, &value) {
                // Already bundled as the engine's core font for this role (works under --sandbox).
            } else if let Some(mut resolved) = font::resolve_system_font_family(context, &value) {
                if inherit_cjk_lang && resolved.index.is_none() && resolved.lang.is_none() {
                    resolved.lang = cjk;
                }
                explicit.push((role, resolved));
            } else if native {
                let help = if context.host().is_sandboxed() {
                    cold!(
                        "With --sandbox, pass a TrueType or OpenType font file path (for example `-V mainfont=/path/font.ttf`)."
                    )
                } else {
                    cold!(
                        "Install the font or pass a TrueType/OpenType font file path (.ttf, .otf, .ttc, .otc)."
                    )
                };
                warn_help(
                    context,
                    "W_PDF_FONT_UNAVAILABLE",
                    say!(
                        "The embedded PDF engine cannot resolve {}='{}'. It uses the core fonts.",
                        name,
                        value
                    ),
                    help,
                );
            }
        }
    }
    explicit
}

pub(super) fn first_text(
    value: Option<&String>,
    lookup: &dyn Fn(&str) -> Vec<String>,
    key: &str,
) -> Option<String> {
    value
        .cloned()
        .or_else(|| lookup(key).into_iter().next())
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

pub(super) fn parse_bates(bates_raw: Option<&str>) -> PdfResult<Option<BatesSpec>> {
    Ok(match bates_raw {
        Some(raw) => Some(BatesSpec::parse(raw).ok_or_else(|| {
            pdf_err(say!("Invalid pdf-bates specification '{}': expected a trailing integer such as CASE-000001.", raw))
        })?),
        None => None,
    })
}

pub(super) fn apply_running_texts(
    settings: &mut layout::Settings,
    options: &EmbeddedPdfOptions,
    info: &DocInfo,
) {
    let title = info.title.clone().unwrap_or_default();
    let running = |text: &Option<String>| text.as_ref().map(|text| text.replace("{title}", &title));
    settings.header = [
        running(&options.header_left),
        running(&options.header_right),
    ];
    settings.footer = [
        running(&options.footer_left),
        running(&options.footer_right),
    ];
}

pub(super) fn parse_css_sheet(
    blocks: &DocumentCss,
    flag: &dyn Fn(&str) -> Option<String>,
    context: &mut Context,
) -> PdfResult<css::Sheet> {
    let borrowed: Vec<css::StyleBlock<'_>> = blocks
        .document
        .iter()
        .map(|block| css::StyleBlock {
            media: block.media.as_deref(),
            css: &block.css,
        })
        .collect();
    let (sheet, warnings) = css::parse_sheets_with_override_warnings(
        &borrowed,
        blocks.document_truncated,
        blocks.explicit.as_deref(),
    );
    let Some(first) = warnings.first() else {
        return Ok(sheet);
    };
    let strict = flag("pdf-css-strict")
        .as_deref()
        .and_then(css::parse_bool_flag)
        .unwrap_or(false);
    if strict {
        for warning in &warnings {
            context.emit_diagnostic(Diagnostic::error(
                "E_PDF_CSS_IGNORED",
                say!(
                    "The embedded PDF engine ignored {} while pdf-css-strict is true.",
                    warning.summary
                ),
            ));
        }
        return Err(pdf_err(say!(
            "pdf-css-strict is true and the embedded PDF engine ignored {}.",
            first.summary
        )));
    }
    for warning in warnings {
        context.emit_diagnostic(
            Diagnostic::warning(
                "W_PDF_CSS_IGNORED",
                say!("The embedded PDF engine ignored {}.", warning.summary),
            )
            .with_help(cold!(
                "Fix or remove the ignored CSS, or set -V pdf-css-strict=true to make ignored CSS an error."
            )),
        );
    }
    Ok(sheet)
}

#[inline(never)]
pub(super) fn configure_highlighting(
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

pub(super) fn report_fonts(fonts: &Fonts, context: &mut Context) -> PdfResult<()> {
    let start = context.diagnostics().len();
    fonts.report(context);
    if context.compat_mode().is_native() && !context.allow_missing_pdf_glyphs() {
        let mut missing = String::new();
        for diagnostic in context.diagnostics().iter().skip(start) {
            if diagnostic.code == "W_PDF_GLYPH_MISSING" {
                missing.push_str(&diagnostic.message);
                missing.push('\n');
            }
        }
        if !missing.is_empty() {
            return Err(pdf_err(missing));
        }
    }
    Ok(())
}
