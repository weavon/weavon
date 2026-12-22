use std::collections::BTreeMap;

use weavon::charts::{ChartOptions, expand_charts};
use weavon::crossref::{CrossrefOptions, chapters_from_meta, resolve_crossrefs};
use weavon::diagrams::{DiagramOptions, DiagramOutput, expand_diagrams};
use weavon::formats;
use weavon::include::{IncludeOptions, expand_includes};
use weavon::rag::{clean_ast_for_llm, resolve_relative_urls};
use weavon::templates::{CompileError, Template};
use weavon_ast::walk::{walk_blocks_mut, walk_inlines_mut};
use weavon_ast::{Block, Inline, MetaValue, Pandoc, Text, drop_deep};
use weavon_core::shared::normalize_line_endings;
use weavon_core::{
    CompatMode, Context, Error, Extension, FormatId, MediaItem, Output, ProgressEvent, Reader,
    ReaderOptions, Source, SourceMap, Sources, Stage, WriterOptions, is_safe_media_segment,
};

use super::filters::{self, FilterScope, Step};
use super::{
    ConvertRequest, ConvertedOutput, Failure, MAX_MEDIA_FILES, REFERENCE_DOC, check_input, invalid,
};
use crate::base64;
use crate::session::{DocumentFilter, Session};

/// The changes to the document between the reader and the writer.
pub(super) struct Transform<'a> {
    pub(super) metadata: Vec<(String, MetaValue)>,
    pub(super) steps: Vec<Step>,
    pub(super) filter_hook: Option<DocumentFilter>,
    pub(super) enable_include: bool,
    pub(super) shift_heading_level_by: i64,
    pub(super) clean: bool,
    pub(super) base_url: Option<&'a str>,
}

#[allow(
    clippy::too_many_arguments,
    reason = "the pipeline takes each conversion option of the request as a separate value"
)]
pub(super) fn run_conversion_pipeline(
    input: &[u8],
    mode: CompatMode,
    from_spec: &weavon_core::FormatSpec,
    to_spec: &weavon_core::FormatSpec,
    raw_to: &str,
    pdf: bool,
    standalone: bool,
    preserve_tabs: bool,
    main_content: bool,
    transform: Transform<'_>,
    mut reader_options: ReaderOptions,
    writer_options: &WriterOptions,
    context: &mut Context,
) -> Result<ConvertedOutput, Failure> {
    let from = from_spec.name.as_str();
    context.report_progress(&ProgressEvent::new(Stage::Read));
    context.check_deadline()?;
    let reader =
        formats::reader_with_mode(from, mode).ok_or_else(|| Error::UnknownReader(from.into()))?;

    let mut doc = match reader {
        Reader::Binary(reader) => reader.read(input, &reader_options, context)?,
        Reader::Text(reader) => {
            let mut text = decode_utf8_input(input)?;
            let is_commonmark = matches!(
                FormatId::from_name(from),
                Some(FormatId::Commonmark | FormatId::Gfm | FormatId::CommonmarkX)
            );
            if preserve_tabs && is_commonmark {
                reader_options.tab_stop = 0;
            } else if !preserve_tabs
                && !is_commonmark
                && !keeps_tabs(from)
                && from != FormatId::Json
            {
                let stop = usize::try_from(reader_options.tab_stop).unwrap_or(4);
                let max_bytes =
                    usize::try_from(context.limits.max_input_size).unwrap_or(usize::MAX);
                text = expand_tabs_owned(text, stop, max_bytes).ok_or_else(|| {
                    invalid(format!(
                        "expanding tabs makes the input larger than the limit of {max_bytes} bytes."
                    ))
                })?;
            }
            let sources = Sources(vec![Source {
                name: Text::default(),
                text: text.into(),
            }]);
            if mode.is_native() && context.source_map().is_empty() {
                *context.source_map_mut() = SourceMap::from_sources(&sources);
            }
            if mode.is_native() && main_content && from == FormatId::Html {
                formats::read_html_main_content(&sources, &reader_options, context)?
            } else {
                reader.read(&sources, &reader_options, context)?
            }
        }
    };

    let Transform {
        metadata,
        steps,
        mut filter_hook,
        enable_include,
        shift_heading_level_by,
        clean,
        base_url,
    } = transform;
    let transform_and_write = || -> Result<Output, Failure> {
        if !reader_options.default_image_extension.is_empty() && is_markdown_reader(from) {
            apply_default_image_extension(&mut doc, &reader_options.default_image_extension);
        }
        for (key, value) in metadata {
            doc.meta.insert(key, value);
        }
        if mode.is_native() {
            let extensions = reader_options.extensions;
            if enable_include || extensions.contains(Extension::XInclude) {
                context.check_deadline()?;
                let include = IncludeOptions {
                    reader_options: reader_options.clone(),
                    ..IncludeOptions::default()
                };
                expand_includes(&mut doc, &include, context)?;
            }
            if extensions.contains(Extension::XDiagrams)
                && let Some(output) = DiagramOutput::for_writer(&to_spec.name)
            {
                context.check_deadline()?;
                let diagrams = DiagramOptions {
                    output,
                    ..DiagramOptions::default()
                };
                expand_diagrams(&mut doc, &diagrams, context)?;
            }
            if extensions.contains(Extension::XCharts)
                && let Some(output) = DiagramOutput::for_writer(&to_spec.name)
            {
                context.check_deadline()?;
                let charts = ChartOptions {
                    output,
                    ..ChartOptions::default()
                };
                expand_charts(&mut doc, &charts, context)?;
            }
            if extensions.contains(Extension::XCrossref) {
                context.check_deadline()?;
                let crossref = CrossrefOptions {
                    chapters: chapters_from_meta(&doc.meta),
                    number_sections: writer_options.number_sections,
                };
                resolve_crossrefs(&mut doc, &crossref, context)?;
            }
        }
        let scope = FilterScope {
            to: &to_spec.name,
            reader_options: &reader_options,
            #[cfg(feature = "lua")]
            writer_options,
        };
        filters::run(&steps, filter_hook.as_mut(), &mut doc, &scope, context)?;
        shift_headings(&mut doc, shift_heading_level_by);
        if mode.is_native() {
            if clean || to_spec.name == FormatId::LlmMarkdown {
                clean_ast_for_llm(&mut doc, base_url);
            } else if let Some(base) = base_url {
                resolve_relative_urls(&mut doc, base);
            }
        }
        context.report_progress(&ProgressEvent::new(Stage::Write));
        context.check_deadline()?;
        if pdf {
            return write_pdf(&doc, writer_options, context).map(Output::Binary);
        }
        let writer = formats::writer_with_mode(&to_spec.name, mode)
            .ok_or_else(|| Error::UnknownWriter(raw_to.into()))?;
        Ok(writer.write(&doc, writer_options, context)?)
    };

    let output = transform_and_write();
    drop_deep(doc);
    Ok(match output? {
        Output::Binary(bytes) => ConvertedOutput::Binary(bytes),
        Output::Text(mut text) => {
            // The program ends a fragment with a line break, as Pandoc does.
            if !standalone && !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            ConvertedOutput::Text(text.into_string())
        }
    })
}

fn decode_utf8_input(bytes: &[u8]) -> Result<String, Failure> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(normalize_line_endings(text)),
        Err(error) => {
            let offset = error.valid_up_to();
            Err(Failure::from(Error::Utf8Decoding {
                source: Text::default(),
                offset: offset as u64,
                byte: bytes.get(offset).copied().unwrap_or_default(),
            }))
        }
    }
}

fn keeps_tabs(reader: &str) -> bool {
    matches!(
        FormatId::from_name(reader),
        Some(FormatId::T2t | FormatId::Man | FormatId::Tsv | FormatId::Mdoc)
    )
}

fn is_markdown_reader(reader: &str) -> bool {
    matches!(
        FormatId::from_name(reader),
        Some(
            FormatId::Markdown
                | FormatId::MarkdownStrict
                | FormatId::MarkdownPhpextra
                | FormatId::MarkdownGithub
                | FormatId::MarkdownMmd
                | FormatId::Commonmark
                | FormatId::CommonmarkX
                | FormatId::Gfm
        )
    )
}

fn apply_default_image_extension(doc: &mut Pandoc, extension: &str) {
    walk_inlines_mut(doc, |inline| {
        if let Inline::Image(b) = inline
            && !b.2.url.starts_with("data:")
            && !b
                .2
                .url
                .rsplit('/')
                .next()
                .is_some_and(|name| name.contains('.'))
        {
            let (_, _, target) = &mut **b;
            if !extension.starts_with('.') {
                target.url.push('.');
            }
            target.url.push_str(extension);
        }
    });
}

fn expand_tabs_owned(text: String, tab_stop: usize, max_len: usize) -> Option<String> {
    if tab_stop == 0 || !text.contains('\t') {
        return Some(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut column = 0;
    for ch in text.chars() {
        match ch {
            '\t' => {
                let spaces = tab_stop - column % tab_stop;
                if out
                    .len()
                    .checked_add(spaces)
                    .is_none_or(|len| len > max_len)
                {
                    return None;
                }
                out.extend(std::iter::repeat_n(' ', spaces));
                column += spaces;
            }
            '\n' => {
                out.push(ch);
                column = 0;
            }
            _ => {
                out.push(ch);
                column += 1;
            }
        }
    }
    Some(out)
}

/// Shifts heading levels on the document tree, matching Pandoc's
/// `--shift-heading-level-by` (leading headings that shift to level 0 become
/// document `title` metadata, and headings below level 1 become paragraphs).
fn shift_headings(doc: &mut Pandoc, by: i64) {
    if by == 0 {
        return;
    }
    if let Some(title) = take_leading_title(&mut doc.blocks, by) {
        doc.meta.insert("title", title);
    }
    if let Some(Block::Div(b)) = doc.blocks.first_mut()
        && b.0.classes.first().is_some_and(|class| class == "section")
        && let Some(title) = take_leading_title(&mut b.1, by)
    {
        doc.meta.insert("title", title);
    }
    walk_blocks_mut(doc, |block| {
        if let Block::Header(b) = block {
            let (level, _, inlines) = &mut **b;
            let new_level = level.wrapping_add(by);
            if new_level < 1 {
                *block = Block::Para(std::mem::take(inlines));
            } else {
                *level = new_level;
            }
        }
    });
}

fn take_leading_title(blocks: &mut Vec<Block>, by: i64) -> Option<MetaValue> {
    let leading = blocks
        .iter()
        .take_while(|block| matches!(block, Block::Header(b) if b.0.wrapping_add(by) == 0))
        .count();
    match blocks.drain(..leading).next_back() {
        Some(Block::Header(b)) => {
            let (_, _, inlines) = *b;
            Some(MetaValue::MetaInlines(inlines))
        }
        _ => None,
    }
}

/// Checks `to` and `pdf_engine` for PDF output. PDF is a native output that
/// only the embedded engine writes, and only with the `pdf` feature.
pub(super) fn check_pdf_request(
    pdf: bool,
    mode: CompatMode,
    engine: Option<&str>,
) -> Result<(), Failure> {
    if !pdf {
        return match engine {
            None => Ok(()),
            Some(_) => Err(invalid("pdf_engine needs to = \"pdf\".")),
        };
    }
    if mode.is_compat() {
        return Err(invalid(
            "PDF output needs native mode. Remove compat or set it to \"native\".",
        ));
    }
    match engine {
        None | Some("embedded") => pdf_available(),
        Some(other) => Err(invalid(format!(
            "unknown pdf_engine \"{other}\". The WebAssembly module has only \"embedded\"."
        ))),
    }
}

#[cfg(feature = "pdf")]
pub(super) fn pdf_available() -> Result<(), Failure> {
    Ok(())
}

#[cfg(not(feature = "pdf"))]
pub(super) fn pdf_available() -> Result<(), Failure> {
    Err(invalid(
        "PDF output needs the \"pdf\" feature, and this module does not have it.",
    ))
}

/// Returns the document bytes of `input` or `input_base64`.
pub(super) fn input_bytes(
    input: Option<String>,
    input_base64: Option<&str>,
    session: &mut Session,
) -> Result<Vec<u8>, Failure> {
    named_input("input", input, input_base64, session)
}

/// Returns the bytes of the document in the field `name`, in the field
/// `name_base64` or in the binary part `name` of the session.
pub(super) fn named_input(
    name: &str,
    text: Option<String>,
    encoded: Option<&str>,
    session: &mut Session,
) -> Result<Vec<u8>, Failure> {
    let max_bytes = session.max_input_bytes();
    let bytes = match (text, encoded, session.parts.remove(name)) {
        (Some(text), None, None) => text.into_bytes(),
        (None, None, Some(bytes)) => bytes,
        (None, Some(encoded), None) => {
            return base64::decode(encoded, max_bytes)
                .map_err(|error| invalid(format!("{name}_base64 {error}.")));
        }
        (None, None, None) => return Err(invalid(format!("give {name} or {name}_base64."))),
        _ => return Err(invalid(format!("give {name} or {name}_base64, not both."))),
    };
    check_input(name, &bytes, max_bytes)?;
    Ok(bytes)
}

/// Returns the binary part `name` of the session or the decoded `encoded`
/// text, and takes its size from `budget`. `None` means that the request has
/// neither.
pub(super) fn part_or_base64(
    name: &str,
    encoded: Option<&str>,
    session: &mut Session,
    budget: &mut usize,
) -> Result<Option<Vec<u8>>, Failure> {
    let max_bytes = session.max_input_bytes();
    let too_large = || {
        invalid(format!(
            "the input and the other files are larger than the limit of {max_bytes} bytes."
        ))
    };
    let bytes = match (session.parts.remove(name), encoded) {
        (None, None) => return Ok(None),
        (Some(bytes), _) => bytes,
        (None, Some(encoded)) => base64::decode(encoded, *budget).map_err(|error| match error {
            base64::DecodeError::TooLarge { .. } => too_large(),
            other => invalid(format!("the file \"{name}\" {other}.")),
        })?,
    };
    *budget = budget.checked_sub(bytes.len()).ok_or_else(too_large)?;
    Ok(Some(bytes))
}

/// Returns the paths under `prefix` in the request and in the binary parts
/// of the session.
fn file_paths(prefix: &str, fields: &BTreeMap<String, String>, session: &Session) -> Vec<String> {
    let parts = session
        .parts
        .keys()
        .filter_map(|name| name.strip_prefix(prefix)?.strip_prefix('/'));
    let mut paths: Vec<String> = fields
        .keys()
        .map(String::as_str)
        .chain(parts)
        .map(str::to_owned)
        .collect();
    paths.sort_unstable();
    paths.dedup();
    paths
}

/// Returns the files that the conversion can read from memory.
pub(super) fn virtual_files(
    request: &ConvertRequest,
    session: &mut Session,
    budget: &mut usize,
) -> Result<BTreeMap<Text, Vec<u8>>, Failure> {
    let paths = file_paths("files", &request.files, session);
    if paths.len() > MAX_MEDIA_FILES {
        return Err(invalid(format!(
            "files has more than {MAX_MEDIA_FILES} files."
        )));
    }
    let mut files = BTreeMap::new();
    for path in paths {
        let encoded = request.files.get(&path).map(String::as_str);
        if let Some(bytes) = part_or_base64(&format!("files/{path}"), encoded, session, budget)? {
            files.insert(Text::from(path), bytes);
        }
    }
    let encoded = request.reference_doc_base64.as_deref();
    if let Some(bytes) = part_or_base64("reference_doc", encoded, session, budget)? {
        files.insert(REFERENCE_DOC.into(), bytes);
    }
    Ok(files)
}

/// Decodes the media files and adds them to the media of `context`. Each
/// path is relative, and each part of it is a safe file name.
pub(super) fn add_media(
    media: &BTreeMap<String, String>,
    session: &mut Session,
    budget: &mut usize,
    context: &mut Context,
) -> Result<(), Failure> {
    let paths = file_paths("media", media, session);
    if paths.len() > MAX_MEDIA_FILES {
        return Err(invalid(format!(
            "media has more than {MAX_MEDIA_FILES} files."
        )));
    }
    for path in paths {
        if !is_safe_media_path(&path) {
            return Err(invalid(format!(
                "the media path \"{path}\" is not a safe relative path."
            )));
        }
        let encoded = media.get(&path).map(String::as_str);
        if let Some(contents) = part_or_base64(&format!("media/{path}"), encoded, session, budget)?
        {
            let item = MediaItem {
                mime_type: media_type(&path).into(),
                contents,
            };
            context.media.insert(path.as_str(), item);
        }
    }
    Ok(())
}

/// Returns `true` for a relative path with `/` between its parts, where
/// each part is a safe file name: no `..`, no absolute path and no drive.
fn is_safe_media_path(path: &str) -> bool {
    !path.is_empty() && path.split('/').all(is_safe_media_segment)
}

/// Returns the MIME type of a media file from its file name extension.
fn media_type(path: &str) -> &'static str {
    let extension = path.rsplit_once('.').map_or("", |(_, extension)| extension);
    match extension.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// Compiles the template of the request, or the default template of `writer`.
///
/// A partial comes from the files of the request or from the `read_file`
/// callback, and then from the embedded data.
pub(super) fn output_template(
    request: &ConvertRequest,
    writer: &str,
    mode: CompatMode,
    context: &mut Context,
) -> Result<Option<Template>, Failure> {
    let Some(source) = &request.template else {
        return default_template(writer, mode, context);
    };
    let clean = |text: &str| text.trim_start_matches('\u{feff}').replace('\r', "");
    let default_name = format!("template.{writer}");
    let name = request.template_name.as_deref().unwrap_or(&default_name);
    let max_depth = context.limits.max_nesting_depth;
    let mut load = |path: &str| -> Result<String, Error> {
        if context.host().file_exists(path) {
            let bytes = context
                .host()
                .read_file(path)
                .map_err(|error| Error::App(format!("{path}: {error}").into()))?;
            return String::from_utf8(bytes)
                .map(|text| clean(&text))
                .map_err(|_| Error::App(format!("{path}: the partial is not valid UTF-8").into()));
        }
        embedded_partial(path)
    };
    compile_template(name, &clean(source), max_depth, &mut load).map(Some)
}

fn embedded_partial(path: &str) -> Result<String, Error> {
    let name = path.rsplit('/').next().unwrap_or(path);
    weavon_data::data_file(&format!("templates/{name}"))
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .map(str::to_owned)
        .ok_or_else(|| Error::CouldNotFindDataFile(path.into()))
}

fn compile_template(
    name: &str,
    source: &str,
    max_depth: usize,
    load: &mut dyn FnMut(&str) -> Result<String, Error>,
) -> Result<Template, Failure> {
    Template::compile(name, source, max_depth, load).map_err(|error| match error {
        CompileError::Partial(error) => Failure::from(error),
        other => Failure::Convert(format!("the template '{other}' is not valid.")),
    })
}

/// Compiles the default template of a writer from the embedded data.
fn default_template(
    writer: &str,
    mode: CompatMode,
    context: &Context,
) -> Result<Option<Template>, Failure> {
    let Some(source) = weavon_data::default_template(writer) else {
        return Ok(None);
    };
    let owned;
    let source = if mode.is_native()
        && matches!(
            FormatId::from_name(writer),
            Some(FormatId::Html | FormatId::Html5 | FormatId::Html4)
        ) {
        owned = source.replacen(
            "<meta name=\"generator\" content=\"pandoc $pandoc-version$\" />",
            &format!(
                "<meta name=\"generator\" content=\"weavon {}\" />",
                weavon::WEAVON_VERSION
            ),
            1,
        );
        owned.as_str()
    } else {
        source
    };
    let name = format!("templates/default.{writer}");
    let max_depth = context.limits.max_nesting_depth;
    compile_template(&name, source, max_depth, &mut embedded_partial).map(Some)
}

/// Writes PDF 1.7 with the embedded engine. It runs no program.
#[cfg(feature = "pdf")]
pub(super) fn write_pdf(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<Vec<u8>, Failure> {
    Ok(weavon_pdf::write_embedded_pdf_from_writer_options(
        doc, options, context,
    )?)
}

#[cfg(not(feature = "pdf"))]
pub(super) fn write_pdf(
    _doc: &Pandoc,
    _options: &WriterOptions,
    _context: &mut Context,
) -> Result<Vec<u8>, Failure> {
    pdf_available().map(|()| Vec::new())
}
