use std::collections::BTreeMap;

use weavon::charts::{ChartOptions, expand_charts};
use weavon::crossref::{CrossrefOptions, chapters_from_meta, resolve_crossrefs};
use weavon::diagrams::{DiagramOptions, DiagramOutput, expand_diagrams};
use weavon::formats;
use weavon::include::{IncludeOptions, expand_includes};
use weavon::rag::{clean_ast_for_llm, resolve_relative_urls};
use weavon_ast::walk::{walk_blocks_mut, walk_inlines_mut};
use weavon_ast::{Block, Inline, MetaValue, Pandoc, Text, drop_deep};
use weavon_core::shared::normalize_line_endings;
use weavon_core::templates::Val;
use weavon_core::{
    CompatMode, Context, Error, Extension, FormatId, FormatSpec, MediaItem, Output, ProgressEvent,
    Reader, ReaderOptions, Source, SourceMap, Sources, Stage, WriterOptions, is_safe_media_segment,
    sniff_format,
};

use super::filters::{self, FilterScope, Step};
use super::options::{
    convert_metadata_map, convert_variables_map, parse_request_options, reader_options,
    writer_options,
};
use super::{
    ConvertRequest, ConvertedOutput, Failure, MAX_MEDIA_FILES, check_input, format_name, invalid,
    template, too_large,
};
use crate::base64;
use crate::session::{DocumentFilter, Session};

const REFERENCE_DOC: &str = "\u{0}reference";

pub(super) struct Conversion {
    request: ConvertRequest,
    mode: CompatMode,
    from: FormatSpec,
    to: FormatSpec,
    pdf: bool,
    standalone: bool,
    input: Vec<u8>,
    metadata: Vec<(String, MetaValue)>,
    steps: Vec<Step>,
    filter_hook: Option<DocumentFilter>,
    reader_options: ReaderOptions,
    writer_options: WriterOptions,
    pub(super) context: Context,
}

impl Conversion {
    pub(super) fn new(mut request: ConvertRequest, session: &mut Session) -> Result<Self, Failure> {
        if let Some(bytes) = request.max_input_bytes {
            if !(1..=super::INPUT_CEILING).contains(&bytes) {
                return Err(invalid(format!(
                    "max_input_bytes must be between 1 and {} bytes.",
                    super::INPUT_CEILING
                )));
            }
            session.set_input_budget(bytes);
        }
        if let Some(bytes) = request.max_output_bytes {
            if !(1..=super::OUTPUT_CEILING).contains(&bytes) {
                return Err(invalid(format!(
                    "max_output_bytes must be between 1 and {} bytes.",
                    super::OUTPUT_CEILING
                )));
            }
            session.set_output_budget(bytes);
        }
        let options = parse_request_options(&request)?;
        let mode = options.mode;
        let mut metadata = convert_metadata_map(&request.metadata)?;
        metadata.extend(filters::citation_metadata(&request));
        let variables = convert_variables_map(&request.variables)?;

        let standalone =
            request.standalone || request.title_prefix.is_some() || request.template.is_some();
        let pdf =
            formats::format_spec_with_mode(&request.to, CompatMode::Native).name == FormatId::Pdf;
        check_pdf_request(pdf, mode, request.pdf_engine.as_deref())?;
        let input = input_bytes(
            request.input.take(),
            request.input_base64.as_deref(),
            session,
        )?;
        let mut budget = session.max_input_bytes() - input.len();
        let mut files = virtual_files(&request, session, &mut budget)?;
        let encoded = request.reference_doc_base64.as_deref();
        let reference_doc = part_or_base64("reference_doc", encoded, session, &mut budget)?;
        let has_reference_doc = reference_doc.is_some();
        files.extend(reference_doc.map(|bytes| (REFERENCE_DOC.into(), bytes)));
        let steps = filters::prepare(&request, session, &mut budget)?;
        let filter_hook = session.hooks.filter.take();
        let mut context = session.context(mode, request.source_date_epoch, files);
        add_media(&request.media, session, &mut budget, &mut context)?;

        let from = match format_name(request.from.as_deref()) {
            Some(from) => from,
            None if mode.is_native() => sniff_format(&input).format,
            None => "markdown",
        };
        let from = formats::format_spec_with_mode(from, mode);
        let to = formats::format_spec_with_mode(&request.to, mode);

        let reader_options = reader_options(&request, &options, &from, standalone)?;
        let mut writer_options = writer_options(&request, options, &to, pdf)?;
        for (key, value) in variables {
            writer_options.variables.insert(key, value);
        }
        if has_reference_doc {
            writer_options.reference_doc = Some(REFERENCE_DOC.into());
        }
        if let Some(title_prefix) = &request.title_prefix {
            writer_options
                .variables
                .insert("title-prefix", Val::text(title_prefix.as_str()));
        }
        if !pdf && standalone {
            let custom = request.template.as_deref().map(|text| template::Custom {
                name: request.template_name.as_deref(),
                text,
            });
            let writer = to.name.as_str();
            template::set_standalone(&mut writer_options, writer, custom.as_ref(), &mut context)?;
        }
        if mode.is_native() {
            context.set_preserve_office_shadow(
                matches!(
                    FormatId::from_name(from.name.as_str()),
                    Some(FormatId::Docx | FormatId::Pptx)
                ) && from.name == to.name,
            );
        }
        Ok(Self {
            request,
            mode,
            from,
            to,
            pdf,
            standalone,
            input,
            metadata,
            steps,
            filter_hook,
            reader_options,
            writer_options,
            context,
        })
    }

    pub(super) fn read(&mut self) -> Result<Pandoc, Failure> {
        let mut doc = self.read_input()?;
        match self.transform(&mut doc) {
            Ok(()) => Ok(doc),
            Err(failure) => {
                drop_deep(doc);
                Err(failure)
            }
        }
    }

    fn read_input(&mut self) -> Result<Pandoc, Failure> {
        let mode = self.mode;
        let from = self.from.name.as_str();
        let context = &mut self.context;
        let options = &mut self.reader_options;
        let input = std::mem::take(&mut self.input);
        context.report_progress(&ProgressEvent::new(Stage::Read));
        context.check_deadline()?;
        let reader = formats::reader_with_mode(from, mode)
            .ok_or_else(|| Error::UnknownReader(from.into()))?;
        let reader = match reader {
            Reader::Binary(reader) => return Ok(reader.read(&input, options, context)?),
            Reader::Text(reader) => reader,
        };
        let mut text = decode_utf8_input(&input)?;
        let is_commonmark = matches!(
            FormatId::from_name(from),
            Some(FormatId::Commonmark | FormatId::Gfm | FormatId::CommonmarkX)
        );
        if self.request.preserve_tabs && is_commonmark {
            options.tab_stop = 0;
        } else if !self.request.preserve_tabs
            && !is_commonmark
            && !keeps_tabs(from)
            && from != FormatId::Json
        {
            let stop = usize::try_from(options.tab_stop).unwrap_or(4);
            let max_bytes = usize::try_from(context.limits.max_input_size).unwrap_or(usize::MAX);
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
        Ok(
            if mode.is_native() && self.request.main_content && from == FormatId::Html {
                formats::read_html_main_content(&sources, options, context)?
            } else {
                reader.read(&sources, options, context)?
            },
        )
    }

    fn transform(&mut self, doc: &mut Pandoc) -> Result<(), Failure> {
        let native = self.mode.is_native();
        let context = &mut self.context;
        let reader_options = &self.reader_options;
        if !reader_options.default_image_extension.is_empty()
            && is_markdown_reader(self.from.name.as_str())
        {
            apply_default_image_extension(doc, &reader_options.default_image_extension);
        }
        for (key, value) in std::mem::take(&mut self.metadata) {
            doc.meta.insert(key, value);
        }
        if native {
            let extensions = reader_options.extensions;
            if self.request.enable_include || extensions.contains(Extension::XInclude) {
                context.check_deadline()?;
                let include = IncludeOptions {
                    reader_options: reader_options.clone(),
                    ..IncludeOptions::default()
                };
                expand_includes(doc, &include, context)?;
            }
            if extensions.contains(Extension::XDiagrams)
                && let Some(output) = DiagramOutput::for_writer(&self.to.name)
            {
                context.check_deadline()?;
                let diagrams = DiagramOptions {
                    output,
                    ..DiagramOptions::default()
                };
                expand_diagrams(doc, &diagrams, context)?;
            }
            if extensions.contains(Extension::XCharts)
                && let Some(output) = DiagramOutput::for_writer(&self.to.name)
            {
                context.check_deadline()?;
                let charts = ChartOptions {
                    output,
                    ..ChartOptions::default()
                };
                expand_charts(doc, &charts, context)?;
            }
            if extensions.contains(Extension::XCrossref) {
                context.check_deadline()?;
                let crossref = CrossrefOptions {
                    chapters: chapters_from_meta(&doc.meta),
                    number_sections: self.writer_options.number_sections,
                };
                resolve_crossrefs(doc, &crossref, context)?;
            }
        }
        let scope = FilterScope {
            to: &self.to.name,
            reader_options,
            #[cfg(feature = "lua")]
            writer_options: &self.writer_options,
        };
        filters::run(&self.steps, self.filter_hook.as_mut(), doc, &scope, context)?;
        shift_headings(doc, self.request.shift_heading_level_by.unwrap_or(0));
        if native {
            let base_url = self.request.base_url.as_deref();
            if self.request.clean || self.to.name == FormatId::LlmMarkdown {
                clean_ast_for_llm(doc, base_url);
            } else if let Some(base) = base_url {
                resolve_relative_urls(doc, base);
            }
        }
        Ok(())
    }

    pub(super) fn write(
        &mut self,
        doc: &Pandoc,
        session: &Session,
    ) -> Result<ConvertedOutput, Failure> {
        let context = &mut self.context;
        context.report_progress(&ProgressEvent::new(Stage::Write));
        context.check_deadline()?;
        if self.pdf {
            return write_pdf(doc, &self.writer_options, session, context)
                .map(ConvertedOutput::Binary);
        }
        let writer = formats::writer_with_mode(&self.to.name, self.mode)
            .ok_or_else(|| Error::UnknownWriter(self.request.to.as_str().into()))?;
        if self.to.name == FormatId::Docx {
            context.limits.max_output_size = session.archive_part_limit();
        }
        Ok(match writer.write(doc, &self.writer_options, context)? {
            Output::Binary(bytes) => ConvertedOutput::Binary(bytes),
            Output::Text(mut text) => {
                // The program ends a fragment with a line break, as Pandoc does.
                if !self.standalone && !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                ConvertedOutput::Text(text.into_string())
            }
        })
    }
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
fn check_pdf_request(pdf: bool, mode: CompatMode, engine: Option<&str>) -> Result<(), Failure> {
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

pub(super) fn part_or_base64(
    name: &str,
    encoded: Option<&str>,
    session: &mut Session,
    budget: &mut usize,
) -> Result<Option<Vec<u8>>, Failure> {
    let max_bytes = session.max_input_bytes();
    let bytes = match (session.parts.remove(name), encoded) {
        (None, None) => return Ok(None),
        (Some(bytes), _) => bytes,
        (None, Some(encoded)) => base64::decode(encoded, *budget).map_err(|error| match error {
            base64::DecodeError::TooLarge { .. } => too_large(max_bytes),
            other => invalid(format!("the file \"{name}\" {other}.")),
        })?,
    };
    *budget = budget
        .checked_sub(bytes.len())
        .ok_or_else(|| too_large(max_bytes))?;
    Ok(Some(bytes))
}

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

fn virtual_files(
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
        if path.contains('\0') {
            return Err(invalid(format!(
                "the file path {path:?} is not valid, because it has a NUL character."
            )));
        }
        let encoded = request.files.get(&path).map(String::as_str);
        if let Some(bytes) = part_or_base64(&format!("files/{path}"), encoded, session, budget)? {
            files.insert(Text::from(path), bytes);
        }
    }
    Ok(files)
}

fn add_media(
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

/// Writes PDF 1.7 with the embedded engine. It runs no program.
#[cfg(feature = "pdf")]
pub(super) fn write_pdf(
    doc: &Pandoc,
    options: &WriterOptions,
    session: &Session,
    context: &mut Context,
) -> Result<Vec<u8>, Failure> {
    Ok(session.with_remote_images(context, |context| {
        weavon_pdf::write_embedded_pdf_from_writer_options(doc, options, context)
    })?)
}

#[cfg(not(feature = "pdf"))]
pub(super) fn write_pdf(
    _doc: &Pandoc,
    _options: &WriterOptions,
    _session: &Session,
    _context: &mut Context,
) -> Result<Vec<u8>, Failure> {
    pdf_available().map(|()| Vec::new())
}
