//! Shared conversion, parsing, rendering, PDF, diff, chunk, and lint engine
//! for the Node.js N-API native addon.

use std::collections::BTreeMap;
use std::sync::Arc;

use napi::{Error as NapiError, Status};

use weavon::crossref::{CrossrefOptions, chapters_from_meta, resolve_crossrefs};
use weavon::formats;
use weavon::lint::{LintOptions, lint_document};
use weavon::pipeline::{PipelineOptions, PipelineResult, convert_bytes, read_bytes};
use weavon::rag::{
    ChunkOptions, DocChunk, chunk_document, clean_ast_for_llm, resolve_relative_urls,
};
use weavon::templates::{CompileError, Template};
use weavon_ast::diff::{DiffOptions, diff_documents, render_criticmarkup_diff};
use weavon_ast::{Pandoc, drop_deep};
use weavon_core::{
    CancelToken, CompatMode, Context, ConversionLimits, Diagnostic, DiagnosticFormat, Error,
    Extension, HtmlMathMethod, Limits, MediaItem, Output, ProgressEvent, ProgressSink, PureHost,
    Reader, ReaderOptions, SniffConfidence, Source, SourceMap, Sources, Stage, WriterOptions,
    default_extensions, is_safe_media_segment, render_human, render_sarif, sniff_format,
    templates::Val,
};
use weavon_pdf::{EmbeddedPdfOptions, PdfPreset, PdfStandard, write_embedded_pdf};

/// Maximum nesting depth safe on default host and libuv worker thread stacks
/// (matching `ast_bridge::MAX_DEPTH`).
pub const MAX_NESTING_DEPTH: usize = 256;

/// Structured engine failure mapped to N-API errors.
#[derive(Debug)]
pub enum EngineError {
    InvalidArg(String),
    Utf8(String),
    Convert(String),
    Cancelled(String),
}

impl From<Error> for EngineError {
    fn from(error: Error) -> Self {
        match error {
            Error::Utf8Decoding {
                source,
                offset,
                byte,
            } => {
                let message = if source.is_empty() {
                    format!(
                        "UTF-8 decoding error at byte offset {offset} ({byte:02x}).\n\
                         The input must be a UTF-8 encoded text."
                    )
                } else {
                    format!(
                        "UTF-8 decoding error in {source} at byte offset {offset} ({byte:02x}).\n\
                         The input must be a UTF-8 encoded text."
                    )
                };
                EngineError::Utf8(message)
            }
            Error::Cancelled => EngineError::Cancelled(error.to_string()),
            _ => EngineError::Convert(error.to_string()),
        }
    }
}

impl From<EngineError> for NapiError {
    fn from(err: EngineError) -> Self {
        match err {
            EngineError::InvalidArg(m) => NapiError::new(Status::InvalidArg, m),
            EngineError::Utf8(m) => NapiError::new(Status::StringExpected, m),
            EngineError::Convert(m) => NapiError::new(Status::GenericFailure, m),
            EngineError::Cancelled(m) => NapiError::new(Status::Cancelled, m),
        }
    }
}

/// Parses compat mode (`"native"` or `"pandoc-3.14"`, with `"pandoc-3.13"` as an alias).
pub fn parse_compat(value: Option<&str>) -> Result<CompatMode, EngineError> {
    match value {
        None | Some("native") => Ok(CompatMode::Native),
        Some(other) => CompatMode::parse(other).ok_or_else(|| {
            EngineError::InvalidArg(
                "compat must be \"native\", \"pandoc-3.14\" or \"pandoc-3.13\".".to_owned(),
            )
        }),
    }
}

/// Parses HTML math method (`"mathml"`, `"plain"`, or `"svg"` in native mode).
pub fn parse_math(value: Option<&str>, mode: CompatMode) -> Result<HtmlMathMethod, EngineError> {
    match value {
        None | Some("mathml") => Ok(HtmlMathMethod::MathMl),
        Some("plain") => Ok(HtmlMathMethod::PlainMath),
        Some("svg") if mode.is_native() => Ok(HtmlMathMethod::MathSvg),
        Some("svg") => Err(EngineError::InvalidArg(
            "math \"svg\" needs native mode. Remove compat or set it to \"native\".".to_owned(),
        )),
        Some(_) => Err(EngineError::InvalidArg(
            "math must be \"mathml\", \"plain\" or \"svg\".".to_owned(),
        )),
    }
}

/// Builds a restricted sandboxed context with optional cancel token, progress sink,
/// source date epoch, and in-memory media entries.
pub fn build_context(
    mode: CompatMode,
    cancel_token: Option<CancelToken>,
    progress: Option<Arc<dyn ProgressSink>>,
    source_date_epoch: Option<i64>,
    media: Option<&BTreeMap<String, Vec<u8>>>,
) -> Result<Context, EngineError> {
    let mut ctx = Context::new(Box::new(PureHost::sandboxed()));
    ctx.set_conversion_limits(ConversionLimits::restricted());
    ctx.limits.max_nesting_depth = MAX_NESTING_DEPTH;
    ctx.set_compat_mode(mode);
    if let Some(token) = cancel_token {
        ctx.set_cancel_token(Some(token));
    }
    if let Some(sink) = progress {
        ctx.set_progress_sink(Some(sink));
    }
    if let Some(epoch) = source_date_epoch {
        ctx.set_source_date_epoch(Some(epoch));
    }
    if let Some(files) = media {
        for (path, contents) in files {
            if path.is_empty() || !path.split('/').all(is_safe_media_segment) {
                return Err(EngineError::InvalidArg(format!(
                    "the media path \"{path}\" is not a safe relative path."
                )));
            }
            ctx.media.insert(
                path.as_str(),
                MediaItem {
                    mime_type: media_type(path).into(),
                    contents: contents.clone(),
                },
            );
        }
    }
    Ok(ctx)
}

fn media_type(path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map_or("", |(_, e)| e);
    match ext.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

fn check_input_size(name: &str, input: &[u8]) -> Result<(), EngineError> {
    let limit = Limits::restricted().max_input_size;
    if input.len() as u64 > limit {
        return Err(EngineError::InvalidArg(format!(
            "{name} is larger than the limit of {limit} bytes."
        )));
    }
    Ok(())
}

fn check_output_size(bytes: &[u8]) -> Result<(), EngineError> {
    let limit = Limits::restricted().max_output_size;
    if bytes.len() as u64 > limit {
        return Err(EngineError::Convert(format!(
            "the output is larger than the limit of {limit} bytes."
        )));
    }
    Ok(())
}

fn decode_utf8(bytes: &[u8], name: &str) -> Result<String, EngineError> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(text.to_owned()),
        Err(error) => {
            let offset = error.valid_up_to();
            Err(EngineError::from(Error::Utf8Decoding {
                source: name.into(),
                offset: offset as u64,
                byte: bytes.get(offset).copied().unwrap_or_default(),
            }))
        }
    }
}

fn default_template(
    writer: &str,
    mode: CompatMode,
    context: &Context,
) -> Result<Option<Template>, EngineError> {
    let Some(source) = weavon_data::default_template(writer) else {
        return Ok(None);
    };
    let owned;
    let source = if mode.is_native() && matches!(writer, "html" | "html5" | "html4") {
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
    let mut load = |path: &str| -> weavon_core::Result<String> {
        let name = path.rsplit('/').next().unwrap_or(path);
        weavon_data::data_file(&format!("templates/{name}"))
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .map(str::to_owned)
            .ok_or_else(|| Error::CouldNotFindDataFile(path.into()))
    };
    let name = format!("templates/default.{writer}");
    let max_depth = context.limits.max_nesting_depth;
    Template::compile(&name, source, max_depth, &mut load)
        .map(Some)
        .map_err(|error| match error {
            CompileError::Partial(error) => EngineError::from(error),
            other => EngineError::Convert(format!("the template '{other}' is not valid.")),
        })
}

/// Sniffs format signature, returning `None` if fallback.
pub fn sniff(bytes: &[u8]) -> Result<Option<&'static str>, EngineError> {
    check_input_size("input", bytes)?;
    let found = sniff_format(bytes);
    Ok((found.confidence != SniffConfidence::Fallback).then_some(found.format))
}

/// Options for parsing input directly into a Rust `Pandoc` AST.
pub struct ParseOpts {
    pub from: Option<String>,
    pub compat: CompatMode,
    pub standalone: bool,
    pub main_content: bool,
    pub clean: bool,
    pub base_url: Option<String>,
}

/// Parses input bytes directly into a Rust `Pandoc` AST without any JSON round-trip.
pub fn parse_document(
    input: &[u8],
    opts: &ParseOpts,
    context: &mut Context,
) -> Result<Pandoc, EngineError> {
    check_input_size("input", input)?;
    let mode = opts.compat;
    if !mode.is_native() && (opts.main_content || opts.clean || opts.base_url.is_some()) {
        return Err(EngineError::InvalidArg(
            "main_content, clean and base_url need native mode. Remove compat or set it to \"native\"."
                .to_owned(),
        ));
    }
    context.set_compat_mode(mode);
    context.report_progress(&ProgressEvent::new(Stage::Read));
    context.check_deadline()?;

    let from_text = match &opts.from {
        Some(from) if !from.is_empty() => from.clone(),
        _ if mode.is_native() => sniff_format(input).format.to_owned(),
        _ => "markdown".to_owned(),
    };
    let from_spec = formats::format_spec_with_mode(&from_text, mode);
    let from = from_spec.name.to_string();
    let reader = formats::reader_with_mode(&from, mode)
        .ok_or_else(|| Error::UnknownReader(from.as_str().into()))?;

    let mut reader_options = ReaderOptions::default();
    reader_options.extensions = from_spec.extensions_with_mode(mode)?;
    reader_options.standalone = opts.standalone;
    reader_options.native_features = mode.is_native();
    reader_options.preserve_yaml_types &= mode.is_native();

    let mut doc = match reader {
        Reader::Binary(reader) => reader.read(input, &reader_options, context)?,
        Reader::Text(reader) => {
            let text = decode_utf8(input, "input")?;
            let sources = Sources(vec![Source {
                name: "input".into(),
                text: text.into(),
            }]);
            if mode.is_native() && context.source_map().is_empty() {
                *context.source_map_mut() = SourceMap::from_sources(&sources);
            }
            if mode.is_native() && opts.main_content && from == "html" {
                formats::read_html_main_content(&sources, &reader_options, context)?
            } else {
                reader.read(&sources, &reader_options, context)?
            }
        }
    };

    let run_native = |doc: &mut Pandoc, context: &mut Context| -> Result<(), EngineError> {
        if mode.is_native() {
            if reader_options.extensions.contains(Extension::XCrossref) {
                context.check_deadline()?;
                let crossref = CrossrefOptions {
                    chapters: chapters_from_meta(&doc.meta),
                    number_sections: false,
                };
                resolve_crossrefs(doc, &crossref, context)?;
            }
            if opts.clean {
                clean_ast_for_llm(doc, opts.base_url.as_deref());
            } else if let Some(base) = &opts.base_url {
                resolve_relative_urls(doc, base);
            }
        }
        Ok(())
    };
    if let Err(err) = run_native(&mut doc, context) {
        drop_deep(doc);
        return Err(err);
    }
    Ok(doc)
}

/// Renders an in-memory `Pandoc` AST directly to `to` format.
pub fn render_document(
    doc: &Pandoc,
    to: &str,
    compat: CompatMode,
    standalone: bool,
    math: HtmlMathMethod,
    context: &mut Context,
) -> Result<Output, EngineError> {
    context.set_compat_mode(compat);
    context.report_progress(&ProgressEvent::new(Stage::Write));
    context.check_deadline()?;

    let to_spec = formats::format_spec_with_mode(to, compat);
    if to_spec.name == "pdf" {
        if compat.is_compat() {
            return Err(EngineError::InvalidArg(
                "PDF output needs native mode. Remove compat or set it to \"native\".".to_owned(),
            ));
        }
        let mut options = WriterOptions::default();
        options.native_features = true;
        let bytes = weavon_pdf::write_embedded_pdf_from_writer_options(doc, &options, context)?;
        check_output_size(&bytes)?;
        return Ok(Output::Binary(bytes));
    }

    let writer = formats::writer_with_mode(&to_spec.name, compat)
        .ok_or_else(|| Error::UnknownWriter(to.into()))?;
    let mut writer_options = WriterOptions::default();
    writer_options.extensions = to_spec.extensions_with_mode(compat)?;
    writer_options.native_features = compat.is_native();
    writer_options.html_math_method = math;
    if standalone && writer.renders_template() {
        writer_options.template = default_template(&to_spec.name, compat, context)?;
        if writer_options.variables.get("pandoc-version").is_none() {
            writer_options
                .variables
                .insert("pandoc-version", Val::text(weavon::PANDOC_VERSION));
        }
    }
    let output = writer.write(doc, &writer_options, context)?;
    Ok(match output {
        Output::Binary(bytes) => {
            check_output_size(&bytes)?;
            Output::Binary(bytes)
        }
        Output::Text(mut text) => {
            if !standalone && !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            check_output_size(text.as_bytes())?;
            Output::Text(text)
        }
    })
}

/// Renders an in-memory `Pandoc` AST directly to PDF bytes using the embedded engine.
pub fn render_pdf(
    doc: &Pandoc,
    preset: Option<&str>,
    standards: Option<&[String]>,
    css: Option<String>,
    context: &mut Context,
) -> Result<Vec<u8>, EngineError> {
    context.set_compat_mode(CompatMode::Native);
    context.report_progress(&ProgressEvent::new(Stage::Layout));
    context.check_deadline()?;

    let parsed_preset = match preset {
        Some(text) => Some(PdfPreset::parse(text).ok_or_else(|| {
            EngineError::InvalidArg(format!(
                "unknown PDF preset '{text}'. Use article, report, book, letter, resume or slides."
            ))
        })?),
        None => None,
    };
    let parsed_standards = match standards {
        Some(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                for part in item.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    let std = PdfStandard::parse(part).ok_or_else(|| {
                        EngineError::InvalidArg(format!(
                            "unknown PDF standard '{part}'. Use a-2b, a-2u or ua-1."
                        ))
                    })?;
                    out.push(std);
                }
            }
            Some(out)
        }
        None => None,
    };

    let options = EmbeddedPdfOptions {
        preset: parsed_preset,
        standards: parsed_standards,
        css,
        ..EmbeddedPdfOptions::default()
    };
    context.report_progress(&ProgressEvent::new(Stage::Write));
    context.check_deadline()?;
    let bytes = write_embedded_pdf(doc, &options, context)?;
    check_output_size(&bytes)?;
    Ok(bytes)
}

/// Options for one-shot sync/async conversion.
pub struct ConvertOpts {
    pub from: Option<String>,
    pub to: String,
    pub compat: CompatMode,
    pub standalone: bool,
    pub math: HtmlMathMethod,
    pub pdf_engine: Option<String>,
    pub main_content: bool,
    pub clean: bool,
    pub base_url: Option<String>,
}

/// Converts input bytes to target format.
pub fn convert_direct(
    input: &[u8],
    opts: &ConvertOpts,
    context: &mut Context,
) -> Result<Output, EngineError> {
    check_input_size("input", input)?;
    let mode = opts.compat;
    if !mode.is_native() && (opts.main_content || opts.clean || opts.base_url.is_some()) {
        return Err(EngineError::InvalidArg(
            "main_content, clean and base_url need native mode. Remove compat or set it to \"native\"."
                .to_owned(),
        ));
    }

    let is_pdf = formats::format_spec_with_mode(&opts.to, CompatMode::Native).name == "pdf";
    if is_pdf {
        if mode.is_compat() {
            return Err(EngineError::InvalidArg(
                "PDF output needs native mode. Remove compat or set it to \"native\".".to_owned(),
            ));
        }
        if let Some(ref engine) = opts.pdf_engine
            && engine != "embedded"
        {
            return Err(EngineError::InvalidArg(format!(
                "unknown pdf_engine \"{engine}\". Only \"embedded\" is supported."
            )));
        }
        let parse_opts = ParseOpts {
            from: opts.from.clone(),
            compat: CompatMode::Native,
            standalone: opts.standalone,
            main_content: opts.main_content,
            clean: opts.clean,
            base_url: opts.base_url.clone(),
        };
        let doc = parse_document(input, &parse_opts, context)?;
        let res = render_document(
            &doc,
            "pdf",
            CompatMode::Native,
            false,
            opts.math.clone(),
            context,
        );
        drop_deep(doc);
        return res;
    } else if opts.pdf_engine.is_some() {
        return Err(EngineError::InvalidArg(
            "pdf_engine needs to = \"pdf\".".to_owned(),
        ));
    }

    context.set_compat_mode(mode);
    let mut pipeline = PipelineOptions::new(mode, opts.to.as_str());
    pipeline.from = opts.from.clone().filter(|s| !s.is_empty());
    pipeline.main_content = opts.main_content;
    pipeline.clean = opts.clean;
    pipeline.base_url = opts.base_url.clone();
    pipeline.writer_options.html_math_method = opts.math.clone();
    if opts.standalone {
        pipeline.reader_options.standalone = true;
        let writer_name = formats::format_spec_with_mode(&opts.to, mode).name;
        let renders = formats::writer_with_mode(&writer_name, mode)
            .is_some_and(|writer| writer.renders_template());
        if renders {
            pipeline.writer_options.template = default_template(&writer_name, mode, context)?;
            if pipeline
                .writer_options
                .variables
                .get("pandoc-version")
                .is_none()
            {
                pipeline
                    .writer_options
                    .variables
                    .insert("pandoc-version", Val::text(weavon::PANDOC_VERSION));
            }
        }
    }
    let PipelineResult {
        output, document, ..
    } = convert_bytes(input, None, &pipeline, context)?;
    drop_deep(document);
    Ok(match output {
        Output::Binary(bytes) => {
            check_output_size(&bytes)?;
            Output::Binary(bytes)
        }
        Output::Text(mut text) => {
            if !opts.standalone && !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            check_output_size(text.as_bytes())?;
            Output::Text(text)
        }
    })
}

/// Compares two documents in native mode.
#[allow(clippy::too_many_arguments)]
pub fn diff_direct(
    old_input: &[u8],
    old_from: Option<&str>,
    new_input: &[u8],
    new_from: Option<&str>,
    to: &str,
    author: Option<&str>,
    date: Option<&str>,
    context: &mut Context,
) -> Result<Output, EngineError> {
    check_input_size("old", old_input)?;
    check_input_size("new", new_input)?;
    let to_lower = to.to_ascii_lowercase();
    let (writer, extra) = match to_lower.as_str() {
        "criticmarkup" => (None, None),
        "html" | "html5" => (Some("html"), None),
        "markdown" | "md" => (Some("markdown"), Some(Extension::XCriticmarkup)),
        "docx" => (Some("docx"), None),
        "json" => (Some("json"), None),
        "pdf" => (Some("pdf"), None),
        _ => {
            return Err(EngineError::InvalidArg(format!(
                "unknown diff format \"{to}\". The formats are criticmarkup, html, markdown, docx, json and pdf."
            )));
        }
    };

    context.set_compat_mode(CompatMode::Native);
    context.report_progress(&ProgressEvent::new(Stage::Read));
    context.check_deadline()?;
    let old_from = old_from.filter(|s| !s.is_empty());
    let new_from = new_from.filter(|s| !s.is_empty());
    let old_doc = read_bytes(old_input, "old", old_from, false, false, context)?.document;
    let new_doc = match read_bytes(new_input, "new", new_from, false, false, context) {
        Ok(read) => read.document,
        Err(err) => {
            drop_deep(old_doc);
            return Err(EngineError::from(err));
        }
    };

    context.report_progress(&ProgressEvent::new(Stage::Diff));
    context.check_deadline()?;
    let diff_opts = DiffOptions {
        author: author.map(Into::into),
        date: date.map(Into::into),
        ..DiffOptions::default()
    };
    let diffed = diff_documents(&old_doc, &new_doc, &diff_opts).document;
    drop_deep(old_doc);
    drop_deep(new_doc);

    context.report_progress(&ProgressEvent::new(Stage::Write));
    context.check_deadline()?;
    let output = match writer {
        None => Ok(Output::Text(render_criticmarkup_diff(&diffed).into())),
        Some("pdf") => {
            let mut options = WriterOptions::default();
            options.native_features = true;
            weavon_pdf::write_embedded_pdf_from_writer_options(&diffed, &options, context)
                .map(Output::Binary)
                .map_err(EngineError::from)
        }
        Some(name) => write_native(&diffed, name, extra, context),
    };
    drop_deep(diffed);
    let output = output?;
    Ok(match output {
        Output::Binary(bytes) => {
            check_output_size(&bytes)?;
            Output::Binary(bytes)
        }
        Output::Text(mut text) => {
            if !text.ends_with('\n') {
                text.push('\n');
            }
            check_output_size(text.as_bytes())?;
            Output::Text(text)
        }
    })
}

fn write_native(
    doc: &Pandoc,
    name: &str,
    extra: Option<Extension>,
    context: &mut Context,
) -> Result<Output, EngineError> {
    let writer = formats::writer_with_mode(name, CompatMode::Native)
        .ok_or_else(|| Error::UnknownWriter(name.into()))?;
    let mut options = WriterOptions::default();
    options.extensions = default_extensions(name);
    options.native_features = true;
    if let Some(extension) = extra {
        options.extensions.enable(extension);
    }
    Ok(writer.write(doc, &options, context)?)
}

/// Chunks an already-parsed in-memory `Pandoc` document.
pub fn chunk_doc(
    doc: &Pandoc,
    max_tokens: usize,
    overlap_tokens: usize,
    clean: bool,
    context: &mut Context,
) -> Result<Vec<DocChunk>, EngineError> {
    context.set_compat_mode(CompatMode::Native);
    context.check_deadline()?;
    let max_tokens = max_tokens.max(1);
    let overlap_tokens = overlap_tokens.min(max_tokens - 1);
    let options = ChunkOptions {
        max_tokens,
        overlap_tokens,
        ..ChunkOptions::default()
    };
    if clean {
        let mut cloned = doc.clone();
        clean_ast_for_llm(&mut cloned, None);
        let res = chunk_document(&cloned, &options, context);
        drop_deep(cloned);
        Ok(res?)
    } else {
        Ok(chunk_document(doc, &options, context)?)
    }
}

/// Parses and chunks raw bytes.
pub fn chunk_direct(
    input: &[u8],
    from: Option<&str>,
    max_tokens: usize,
    overlap_tokens: usize,
    main_content: bool,
    clean: bool,
    context: &mut Context,
) -> Result<Vec<DocChunk>, EngineError> {
    check_input_size("input", input)?;
    let max_tokens = max_tokens.max(1);
    let overlap_tokens = overlap_tokens.min(max_tokens - 1);
    context.set_compat_mode(CompatMode::Native);
    context.report_progress(&ProgressEvent::new(Stage::Read));
    context.check_deadline()?;
    let from = from.filter(|s| !s.is_empty());
    let loaded = read_bytes(input, "input", from, main_content, clean, context)?;
    let options = ChunkOptions {
        max_tokens,
        overlap_tokens,
        ..ChunkOptions::default()
    };
    let chunks = chunk_document(&loaded.document, &options, context);
    drop_deep(loaded.document);
    Ok(chunks?)
}

/// Lint result representation.
pub enum LintOutput {
    Diagnostics(Vec<Diagnostic>, SourceMap),
    SarifJson(String),
    Human(String),
}

/// Lints an in-memory document.
pub fn lint_doc(
    doc: &Pandoc,
    raw_source: Option<&str>,
    format: &str,
    context: &mut Context,
) -> Result<LintOutput, EngineError> {
    let diag_format = DiagnosticFormat::parse(format).ok_or_else(|| {
        EngineError::InvalidArg(format!(
            "unknown lint format \"{format}\". The formats are json, sarif and human."
        ))
    })?;
    context.set_compat_mode(CompatMode::Native);
    context.check_deadline()?;
    let findings = lint_document(doc, raw_source, &LintOptions::default(), context);
    let sources = context.source_map().clone();
    match diag_format {
        DiagnosticFormat::Json => Ok(LintOutput::Diagnostics(findings, sources)),
        DiagnosticFormat::Sarif => Ok(LintOutput::SarifJson(render_sarif(
            &findings,
            &sources,
            weavon::WEAVON_VERSION,
        ))),
        DiagnosticFormat::Human => Ok(LintOutput::Human(render_human(&findings, &sources, false))),
    }
}

/// Parses and lints raw bytes.
pub fn lint_direct(
    input: &[u8],
    from: Option<&str>,
    format: &str,
    context: &mut Context,
) -> Result<LintOutput, EngineError> {
    check_input_size("input", input)?;
    let _ = DiagnosticFormat::parse(format).ok_or_else(|| {
        EngineError::InvalidArg(format!(
            "unknown lint format \"{format}\". The formats are json, sarif and human."
        ))
    })?;
    context.set_compat_mode(CompatMode::Native);
    context.report_progress(&ProgressEvent::new(Stage::Read));
    context.check_deadline()?;
    let from = from.filter(|s| !s.is_empty());
    let loaded = read_bytes(input, "input", from, false, false, context)?;
    let res = lint_doc(&loaded.document, loaded.text.as_deref(), format, context);
    drop_deep(loaded.document);
    res
}
