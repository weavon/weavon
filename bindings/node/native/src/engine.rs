//! Shared conversion, parsing, rendering, PDF, diff, chunk, and lint engine
//! for the Node.js N-API native addon.

use std::collections::BTreeMap;

use napi::{Error as NapiError, Status};

use weavon::formats;
use weavon::lint::{LintOptions, lint_document};
use weavon::rag::{ChunkOptions, DocChunk, chunk_document, clean_ast_for_llm};
use weavon_ast::{Pandoc, drop_deep};
use weavon_core::{
    CompatMode, Context, Diagnostic, DiagnosticFormat, Error, HtmlMathMethod, Limits, MediaItem,
    Output, SourceMap, WriterOptions, is_safe_media_segment, render_human, render_sarif,
};
use weavon_pdf::{EmbeddedPdfOptions, PdfPreset, PdfStandard, write_embedded_pdf};
use weavon_wasm::api::{
    CODE_INVALID_ARG, CODE_UTF8, WasmOutput, check_pdf_glyphs, set_default_template,
};
use weavon_wasm::session::Session;

/// Maximum nesting depth safe on default host and libuv worker thread stacks
/// (matching `ast_bridge::MAX_DEPTH`).
pub const MAX_NESTING_DEPTH: usize = 256;

/// Structured engine failure mapped to N-API errors.
#[derive(Debug)]
pub enum EngineError {
    InvalidArg(String),
    Utf8(String),
    Convert(String),
}

impl From<WasmOutput> for EngineError {
    fn from(output: WasmOutput) -> Self {
        let message = output.message();
        match output.code {
            CODE_INVALID_ARG => EngineError::InvalidArg(message),
            CODE_UTF8 => EngineError::Utf8(message),
            _ => EngineError::Convert(message),
        }
    }
}

impl From<Error> for EngineError {
    fn from(error: Error) -> Self {
        WasmOutput::from(error).into()
    }
}

impl From<EngineError> for NapiError {
    fn from(err: EngineError) -> Self {
        match err {
            EngineError::InvalidArg(m) => NapiError::new(Status::InvalidArg, m),
            EngineError::Utf8(m) => NapiError::new(Status::StringExpected, m),
            EngineError::Convert(m) => NapiError::new(Status::GenericFailure, m),
        }
    }
}

pub fn parse_compat(value: Option<&str>) -> Result<CompatMode, EngineError> {
    match value {
        None | Some("native") => Ok(CompatMode::Native),
        Some(other) => CompatMode::parse(other).ok_or_else(|| {
            EngineError::InvalidArg(
                "compat must be \"native\", \"pandoc\", \"pandoc-3.15\", \"pandoc-3.14\" or \"pandoc-3.13\"."
                    .to_owned(),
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

/// Builds a restricted sandboxed context.
pub fn build_context(
    mode: CompatMode,
    source_date_epoch: Option<i64>,
    media: BTreeMap<String, Vec<u8>>,
) -> Result<Context, EngineError> {
    let mut ctx =
        Session::library(MAX_NESTING_DEPTH).context(mode, source_date_epoch, BTreeMap::new());
    for (path, contents) in media {
        if path.is_empty() || !path.split('/').all(is_safe_media_segment) {
            return Err(EngineError::InvalidArg(format!(
                "the media path \"{path}\" is not a safe relative path."
            )));
        }
        let mime_type = media_type(&path).into();
        ctx.media.insert(
            path,
            MediaItem {
                mime_type,
                contents,
            },
        );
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

fn check_output_size(bytes: &[u8]) -> Result<(), EngineError> {
    let limit = Limits::restricted().max_output_size;
    if bytes.len() as u64 > limit {
        return Err(EngineError::Convert(format!(
            "the output is larger than the limit of {limit} bytes."
        )));
    }
    Ok(())
}

fn check_pdf_output(bytes: &[u8], context: &Context) -> Result<(), EngineError> {
    check_pdf_glyphs(context).map_err(EngineError::Convert)?;
    check_output_size(bytes)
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
    weavon_core::set_language_from_meta(context, &doc.meta);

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
        check_pdf_output(&bytes, context)?;
        return Ok(Output::Binary(bytes));
    }

    let writer = formats::writer_with_mode(&to_spec.name, compat)
        .ok_or_else(|| Error::UnknownWriter(to.into()))?;
    let mut writer_options = WriterOptions::default();
    writer_options.extensions = to_spec.extensions_with_mode(compat)?;
    writer_options.native_features = compat.is_native();
    writer_options.html_math_method = math;
    if standalone {
        set_default_template(&mut writer_options, &to_spec.name, context)?;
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
    weavon_core::set_language_from_meta(context, &doc.meta);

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
    let bytes = write_embedded_pdf(doc, &options, context)?;
    check_pdf_output(&bytes, context)?;
    Ok(bytes)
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
