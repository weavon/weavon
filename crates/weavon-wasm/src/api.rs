//! The safe operations of the module.
//!
//! Each operation takes the bytes of a JSON request and returns a
//! [`WasmOutput`]. On success, `code` is [`CODE_OK`] and `data` holds the
//! output bytes. On failure, `code` is one of the other `CODE_` constants
//! and `data` holds the UTF-8 JSON object `{"error": "..."}`.
//!
//! Each operation:
//!
//! - runs on [`PureHost::sandboxed`] with the limits of
//!   [`Limits::restricted`], so it does not read or write host files, use
//!   the network or read the environment;
//! - sets no deadline, because `std::time::Instant::now` stops the module
//!   on `wasm32-unknown-unknown`;
//! - rejects an input larger than [`MAX_INPUT_BYTES`] and an output larger
//!   than [`MAX_OUTPUT_BYTES`];
//! - frees each document tree with [`drop_deep`], so a deep tree does not
//!   overflow the small stack of a WebAssembly module.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use weavon::charts::{ChartOptions, expand_charts};
use weavon::crossref::{CrossrefOptions, chapters_from_meta, resolve_crossrefs};
use weavon::diagrams::{DiagramOptions, DiagramOutput, expand_diagrams};
use weavon::formats;
use weavon::include::{IncludeOptions, expand_includes};
use weavon::lint::{LintOptions, lint_document};
use weavon::pipeline::{ReadDocument, read_bytes};
use weavon::rag::{
    ChunkOptions, chunk_document, chunks_to_jsonl, clean_ast_for_llm, resolve_relative_urls,
};
use weavon::templates::{CompileError, Template};
use weavon_ast::diff::{DiffOptions, diff_documents, render_criticmarkup_diff};
use weavon_ast::json::JsonWriter;
use weavon_ast::walk::{walk_blocks_mut, walk_inlines_mut};
use weavon_ast::{Block, Inline, MetaValue, Pandoc, Text, drop_deep};
use weavon_core::{
    CaptionPosition, CiteMethod, CompatMode, Context, DiagnosticFormat, Error, Extension,
    HighlightMethod, HtmlMathMethod, Limits, MediaItem, ObfuscationMethod, Output, ProgressEvent,
    PureHost, Reader, ReaderOptions, ReferenceLocation, SniffConfidence, Source, SourceMap,
    Sources, Stage, TopLevelDivision, TrackChanges, WrapOption, WriterOptions,
    is_safe_media_segment, render_human, render_json, render_sarif,
    templates::{Context as TemplateContext, Val},
};

use crate::base64;
use weavon_core::shared::normalize_line_endings;

/// The call succeeded.
pub const CODE_OK: i32 = 0;
/// An argument or a request field is not valid.
pub const CODE_INVALID_ARG: i32 = 1;
/// The conversion failed.
pub const CODE_CONVERT: i32 = 2;
/// Weavon stopped on an internal error.
pub const CODE_PANIC: i32 = 3;
/// The request or a text input is not valid UTF-8.
pub const CODE_UTF8: i32 = 4;

/// The largest input in bytes: the text or decoded bytes of the document
/// plus the decoded media files (16 MiB).
pub const MAX_INPUT_BYTES: usize = 16 << 20;
/// The largest serialized JSON request buffer in bytes (32 MiB, covering
/// base64 expansion of a 16 MiB binary input or two 16 MiB diff inputs).
pub const MAX_REQUEST_BYTES: usize = MAX_INPUT_BYTES * 2;
/// The largest output in bytes (32 MiB).
pub const MAX_OUTPUT_BYTES: usize = 32 << 20;
/// The maximum nesting depth accepted by WebAssembly calls (matching the C ABI).
pub const MAX_NESTING_DEPTH: usize = 512;
/// The largest number of media files in one request.
pub const MAX_MEDIA_FILES: usize = 256;
/// The largest token count of one chunk that [`chunk`] accepts. A larger
/// value becomes this value.
pub const MAX_CHUNK_TOKENS: usize = 1 << 20;

/// The result of an operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WasmOutput {
    /// [`CODE_OK`] or one of the error codes.
    pub code: i32,
    /// The output bytes, or the JSON error object.
    pub data: Vec<u8>,
}

impl WasmOutput {
    /// Returns a successful result.
    pub fn ok(data: Vec<u8>) -> Self {
        WasmOutput {
            code: CODE_OK,
            data,
        }
    }

    /// Returns a failed result with the JSON object `{"error": message}`.
    pub fn error(code: i32, message: &str) -> Self {
        let data = serde_json::json!({ "error": message }).to_string();
        WasmOutput {
            code,
            data: data.into_bytes(),
        }
    }

    /// Returns `true` when the operation succeeded.
    pub fn is_ok(&self) -> bool {
        self.code == CODE_OK
    }
}

/// Why an operation failed.
#[derive(Debug)]
enum Failure {
    InvalidArg(String),
    Utf8(String),
    Convert(String),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match error {
            Error::Utf8Decoding {
                source,
                offset,
                byte,
            } => Failure::Utf8(format_utf8_error(&source, offset, byte)),
            _ => Failure::Convert(error.to_string()),
        }
    }
}

fn format_utf8_error(source: &str, offset: u64, byte: u8) -> String {
    if source.is_empty() {
        format!(
            "UTF-8 decoding error at byte offset {offset} ({byte:02x}).\n\
             The input must be a UTF-8 encoded text."
        )
    } else {
        format!(
            "UTF-8 decoding error in {source} at byte offset {offset} ({byte:02x}).\n\
             The input must be a UTF-8 encoded text."
        )
    }
}

fn invalid(message: impl Into<String>) -> Failure {
    Failure::InvalidArg(message.into())
}

/// Makes the result of an operation. An output larger than
/// [`MAX_OUTPUT_BYTES`] is a conversion error.
fn finish(result: Result<Vec<u8>, Failure>) -> WasmOutput {
    finish_with_limit(result, MAX_OUTPUT_BYTES)
}

fn finish_with_limit(result: Result<Vec<u8>, Failure>, max_bytes: usize) -> WasmOutput {
    match result {
        Ok(bytes) if bytes.len() > max_bytes => WasmOutput::error(
            CODE_CONVERT,
            &format!("the output is larger than the limit of {max_bytes} bytes."),
        ),
        Ok(bytes) => WasmOutput::ok(bytes),
        Err(Failure::InvalidArg(message)) => WasmOutput::error(CODE_INVALID_ARG, &message),
        Err(Failure::Utf8(message)) => WasmOutput::error(CODE_UTF8, &message),
        Err(Failure::Convert(message)) => WasmOutput::error(CODE_CONVERT, &message),
    }
}

/// Decodes a JSON request. An unknown field is an error, so a typing error
/// in a field name does not go unseen.
fn parse<T: DeserializeOwned>(request: &[u8]) -> Result<T, Failure> {
    if request.len() > MAX_REQUEST_BYTES {
        return Err(invalid(format!(
            "the request is larger than the limit of {MAX_REQUEST_BYTES} bytes."
        )));
    }
    let text = std::str::from_utf8(request)
        .map_err(|_| Failure::Utf8("the request is not valid UTF-8.".to_owned()))?;
    serde_json::from_str(text)
        .map_err(|error| invalid(format!("the request is not valid: {error}")))
}

/// Rejects a text input that is larger than [`MAX_INPUT_BYTES`].
fn check_input(name: &str, input: &[u8]) -> Result<(), Failure> {
    if input.len() > MAX_INPUT_BYTES {
        return Err(invalid(format!(
            "{name} is larger than the limit of {MAX_INPUT_BYTES} bytes."
        )));
    }
    Ok(())
}

/// The limits of each operation: [`Limits::restricted`] with the input and
/// output limits of the module and lower limits for resources and archives.
fn wasm_limits() -> Limits {
    let mut limits = Limits::restricted();
    limits.max_input_size = MAX_INPUT_BYTES as u64;
    limits.max_output_size = MAX_OUTPUT_BYTES as u64;
    limits.max_resource_size = MAX_INPUT_BYTES as u64;
    limits.max_embedded_size = MAX_OUTPUT_BYTES as u64;
    limits.max_archive_size = limits.max_archive_size.min((MAX_OUTPUT_BYTES * 2) as u64);
    limits.max_nesting_depth = MAX_NESTING_DEPTH;
    limits
}

/// Returns a context with no system access, the limits of the module and
/// no deadline.
fn sandboxed_context(mode: CompatMode, source_date_epoch: Option<i64>) -> Context {
    let mut context = Context::new(Box::new(PureHost::sandboxed()));
    context.limits = wasm_limits();
    context.set_compat_mode(mode);
    context.set_deadline(None);
    if source_date_epoch.is_some() {
        context.set_source_date_epoch(source_date_epoch);
    }
    context
}

/// Returns an optional format name. An empty name is no name.
fn format_name(from: Option<&str>) -> Option<&str> {
    from.filter(|name| !name.is_empty())
}

// ---------------------------------------------------------------------------
// version and sniff_format

/// The Cargo features of the module and whether each one is on.
fn features() -> Vec<&'static str> {
    let all = cfg!(feature = "all-formats");
    let epub = cfg!(feature = "epub") || all;
    let core = cfg!(feature = "core-bundle") || all;
    [
        ("markdown", core),
        ("html", core || epub),
        ("pdf", cfg!(feature = "pdf")),
        ("latex", cfg!(feature = "latex") || all),
        ("office", cfg!(feature = "office") || all),
        ("epub", epub),
        ("academic", cfg!(feature = "academic") || all),
        ("all-formats", all),
    ]
    .into_iter()
    .filter_map(|(name, on)| on.then_some(name))
    .collect()
}

/// Returns `{"version", "pandoc_version", "features"}` as JSON.
pub fn version() -> WasmOutput {
    let value = serde_json::json!({
        "version": weavon::WEAVON_VERSION,
        "pandoc_version": weavon::PANDOC_VERSION,
        "features": features(),
    });
    WasmOutput::ok(value.to_string().into_bytes())
}

/// Returns the input format of `bytes` as JSON: `{"format": "docx"}`, or
/// `{"format": null}` when no format signature matches.
pub fn sniff_format(bytes: &[u8]) -> WasmOutput {
    finish(check_input("input", bytes).map(|()| {
        let found = weavon_core::sniff_format(bytes);
        let format = (found.confidence != SniffConfidence::Fallback).then_some(found.format);
        serde_json::json!({ "format": format })
            .to_string()
            .into_bytes()
    }))
}

// ---------------------------------------------------------------------------
// convert

/// Built-in syntax highlighting style names matching Pandoc / `weavon-cli`.
const HIGHLIGHT_STYLES: [&str; 8] = [
    "pygments",
    "tango",
    "espresso",
    "zenburn",
    "kate",
    "monochrome",
    "breezedark",
    "haddock",
];

/// The request of [`convert`] and [`convert_with_log`].
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConvertRequest {
    input: Option<String>,
    input_base64: Option<String>,
    from: Option<String>,
    to: String,
    #[serde(default)]
    standalone: bool,
    compat: Option<String>,
    compat_mode: Option<String>,
    math: Option<String>,
    html_math_method: Option<String>,
    source_date_epoch: Option<i64>,
    pdf_engine: Option<String>,
    #[serde(default)]
    media: BTreeMap<String, String>,
    #[serde(default)]
    main_content: bool,
    #[serde(default)]
    clean: bool,
    base_url: Option<String>,
    toc: Option<bool>,
    table_of_contents: Option<bool>,
    toc_depth: Option<i64>,
    number_sections: Option<bool>,
    number_offset: Option<Vec<i64>>,
    shift_heading_level_by: Option<i64>,
    wrap: Option<String>,
    columns: Option<i64>,
    tab_stop: Option<i64>,
    #[serde(default)]
    strip_comments: bool,
    #[serde(default)]
    preserve_tabs: bool,
    #[serde(default)]
    ascii: bool,
    #[serde(default)]
    metadata: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    variables: BTreeMap<String, serde_json::Value>,
    highlight_style: Option<String>,
    syntax_highlighting: Option<String>,
    #[serde(default)]
    listings: bool,
    dpi: Option<i64>,
    default_image_extension: Option<String>,
    #[serde(default)]
    section_divs: bool,
    email_obfuscation: Option<String>,
    id_prefix: Option<String>,
    identifier_prefix: Option<String>,
    title_prefix: Option<String>,
    top_level_division: Option<String>,
    #[serde(default)]
    reference_links: bool,
    reference_location: Option<String>,
    #[serde(default)]
    setext_headers: bool,
    #[serde(default)]
    html_q_tags: bool,
    #[serde(default)]
    incremental: bool,
    slide_level: Option<i64>,
    #[serde(default)]
    list_of_figures: bool,
    #[serde(default)]
    list_of_tables: bool,
    track_changes: Option<String>,
    indented_code_classes: Option<Vec<String>>,
    cite_method: Option<String>,
    #[serde(default)]
    list_tables: bool,
    figure_caption_position: Option<String>,
    table_caption_position: Option<String>,
}

/// Converted output before wire framing.
enum ConvertedOutput {
    Text(String),
    Binary(Vec<u8>),
}

impl ConvertedOutput {
    fn byte_len(&self) -> usize {
        match self {
            ConvertedOutput::Text(text) => text.len(),
            ConvertedOutput::Binary(bytes) => bytes.len(),
        }
    }

    fn into_bytes(self) -> Vec<u8> {
        match self {
            ConvertedOutput::Text(text) => text.into_bytes(),
            ConvertedOutput::Binary(bytes) => bytes,
        }
    }
}

/// Converts a document.
///
/// Returns the raw output bytes on success. For the same conversion together
/// with the Pandoc-compatible structured warning log, see [`convert_with_log`].
///
/// The request fields include `input` (text) or `input_base64` (bytes), `from`
/// (`None` sniffs the bytes in native mode and uses `markdown` in compat
/// mode), `to`, `standalone`, `compat`/`compat_mode` (`native` or
/// `pandoc-3.14`), `math`/`html_math_method` (`plain`, `mathml`, `mathjax`,
/// `katex`, `webtex`, `gladtex`, or `svg`/`mathsvg` in native mode),
/// `source_date_epoch`, `pdf_engine` (`embedded`), `media`, `main_content`,
/// `clean`, `base_url`, and common Pandoc reader/writer options (`toc`,
/// `toc_depth`, `number_sections`, `number_offset`, `shift_heading_level_by`,
/// `wrap`, `columns`, `tab_stop`, `strip_comments`, `preserve_tabs`, `ascii`,
/// `metadata`, `variables`, `highlight_style`/`syntax_highlighting`,
/// `listings`, `dpi`, `default_image_extension`, `section_divs`,
/// `email_obfuscation`, `id_prefix`/`identifier_prefix`, `title_prefix`,
/// `top_level_division`, `reference_links`, `reference_location`,
/// `setext_headers`, `html_q_tags`, `incremental`, `slide_level`,
/// `list_of_figures`, `list_of_tables`, `track_changes`,
/// `indented_code_classes`, `cite_method`, `list_tables`,
/// `figure_caption_position`, `table_caption_position`).
pub fn convert(request: &[u8]) -> WasmOutput {
    finish(
        parse(request)
            .and_then(convert_request_with_context)
            .map(|(output, _)| output.into_bytes()),
    )
}

/// Converts a document and returns a JSON object containing the converted
/// output and the Pandoc-compatible structured log (`context.log`).
///
/// For text output formats, the JSON payload is `{"output": "...", "log": [...]}`.
/// For binary output formats (such as `pdf`, `docx`, or `epub`), the JSON
/// payload is `{"output_base64": "...", "log": [...]}`.
pub fn convert_with_log(request: &[u8]) -> WasmOutput {
    let result = parse(request)
        .and_then(convert_request_with_context)
        .and_then(|(output, context)| {
            if output.byte_len() > MAX_OUTPUT_BYTES {
                return Err(Failure::Convert(format!(
                    "the output is larger than the limit of {MAX_OUTPUT_BYTES} bytes."
                )));
            }
            let capacity = match &output {
                ConvertedOutput::Text(text) => text.len() + 64,
                ConvertedOutput::Binary(bytes) => bytes.len().div_ceil(3) * 4 + 64,
            };
            let mut writer = JsonWriter::with_capacity(capacity);
            writer.object(|w| {
                match &output {
                    ConvertedOutput::Text(text) => {
                        w.field_str("output", text);
                    }
                    ConvertedOutput::Binary(bytes) => {
                        let encoded = base64::encode(bytes);
                        w.field_str("output_base64", &encoded);
                    }
                }
                w.field("log", |w| {
                    weavon::log_json::write_log_array(
                        w,
                        context.log(),
                        context.limits.max_nesting_depth,
                    );
                });
            });
            Ok(writer.into_string().into_bytes())
        });
    // Allow base64 + JSON framing overhead above the raw `MAX_OUTPUT_BYTES` check.
    finish_with_limit(result, MAX_OUTPUT_BYTES * 2)
}

fn exclusive_option<T>(
    first: Option<T>,
    first_name: &str,
    second: Option<T>,
    second_name: &str,
) -> Result<Option<T>, Failure> {
    match (first, second) {
        (Some(_), Some(_)) => Err(invalid(format!(
            "give {first_name} or {second_name}, not both."
        ))),
        (Some(v), None) | (None, Some(v)) => Ok(Some(v)),
        (None, None) => Ok(None),
    }
}

fn convert_request_with_context(
    request: ConvertRequest,
) -> Result<(ConvertedOutput, Context), Failure> {
    let compat_raw =
        exclusive_option(request.compat, "compat", request.compat_mode, "compat_mode")?;
    let mode = compat_mode(compat_raw.as_deref())?;
    let math_raw = exclusive_option(
        request.math,
        "math",
        request.html_math_method,
        "html_math_method",
    )?;
    let math = math_method(math_raw.as_deref(), mode)?;
    if !mode.is_native() && (request.main_content || request.clean || request.base_url.is_some()) {
        return Err(invalid(
            "main_content, clean and base_url need native mode. Remove compat or set it to \"native\".",
        ));
    }
    let toc = exclusive_option(
        request.toc,
        "toc",
        request.table_of_contents,
        "table_of_contents",
    )?
    .unwrap_or(false);
    let toc_depth = match request.toc_depth {
        Some(depth) if !(1..=6).contains(&depth) => {
            return Err(invalid("toc_depth must be between 1 and 6."));
        }
        other => other,
    };
    let columns = positive_option("columns", request.columns)?;
    let tab_stop = positive_option("tab_stop", request.tab_stop)?;
    let dpi = positive_option("dpi", request.dpi)?;
    let slide_level = match request.slide_level {
        Some(level) if !(0..=6).contains(&level) => {
            return Err(invalid("slide_level must be between 0 and 6."));
        }
        other => other,
    };
    let wrap = wrap_option(request.wrap.as_deref())?;
    let email_obfuscation = email_obfuscation_option(request.email_obfuscation.as_deref())?;
    let top_level_division = top_level_division_option(request.top_level_division.as_deref())?;
    let reference_location = reference_location_option(request.reference_location.as_deref())?;
    let track_changes = track_changes_option(request.track_changes.as_deref())?;
    let cite_method = cite_method_option(request.cite_method.as_deref())?;
    let figure_caption_position = caption_position_option(
        "figure_caption_position",
        request.figure_caption_position.as_deref(),
    )?;
    let table_caption_position = caption_position_option(
        "table_caption_position",
        request.table_caption_position.as_deref(),
    )?;
    let id_prefix = exclusive_option(
        request.id_prefix,
        "id_prefix",
        request.identifier_prefix,
        "identifier_prefix",
    )?;
    let highlight_raw = exclusive_option(
        request.highlight_style,
        "highlight_style",
        request.syntax_highlighting,
        "syntax_highlighting",
    )?;
    let (highlight_method, highlight_style, listings) =
        highlight_options(highlight_raw.as_deref(), request.listings)?;

    let metadata_overrides = convert_metadata_map(&request.metadata)?;
    let variable_overrides = convert_variables_map(&request.variables)?;

    let standalone = request.standalone || request.title_prefix.is_some();
    let pdf = formats::format_spec_with_mode(&request.to, CompatMode::Native).name == "pdf";
    check_pdf_request(pdf, mode, request.pdf_engine.as_deref())?;
    let input = input_bytes(request.input, request.input_base64.as_deref())?;
    let budget = MAX_INPUT_BYTES - input.len();
    let mut context = sandboxed_context(mode, request.source_date_epoch);
    add_media(&request.media, budget, &mut context)?;

    let from_text = match format_name(request.from.as_deref()) {
        Some(from) => from.to_owned(),
        None if mode.is_native() => weavon_core::sniff_format(&input).format.to_owned(),
        None => "markdown".to_owned(),
    };
    let from_spec = formats::format_spec_with_mode(&from_text, mode);
    let to_spec = formats::format_spec_with_mode(&request.to, mode);

    let mut reader_options = ReaderOptions::default();
    reader_options.extensions = from_spec.extensions_with_mode(mode)?;
    reader_options.standalone = standalone;
    reader_options.native_features = mode.is_native();
    reader_options.preserve_yaml_types &= mode.is_native();
    if let Some(cols) = columns {
        reader_options.columns = cols;
    }
    if let Some(stop) = tab_stop {
        reader_options.tab_stop = stop;
    }
    reader_options.strip_comments = request.strip_comments;
    if let Some(ext) = request.default_image_extension {
        reader_options.default_image_extension = ext.into();
    }
    if let Some(changes) = track_changes {
        reader_options.track_changes = changes;
    }
    if let Some(classes) = request.indented_code_classes {
        reader_options.indented_code_classes = classes.into_iter().map(Into::into).collect();
    }

    let mut writer_options = WriterOptions::default();
    if !pdf {
        writer_options.extensions = to_spec.extensions_with_mode(mode)?;
    }
    writer_options.native_features = mode.is_native();
    writer_options.html_math_method = math;
    writer_options.table_of_contents = toc;
    if let Some(depth) = toc_depth {
        writer_options.toc_depth = depth;
    }
    let number_sections = request
        .number_sections
        .unwrap_or(request.number_offset.is_some());
    writer_options.number_sections = number_sections;
    if let Some(offset) = request.number_offset {
        writer_options.number_offset = offset;
    }
    if let Some(wrap) = wrap {
        writer_options.wrap_text = wrap;
    }
    if let Some(cols) = columns {
        writer_options.columns = cols;
    }
    if let Some(stop) = tab_stop {
        writer_options.tab_stop = stop;
    }
    writer_options.prefer_ascii = request.ascii;
    writer_options.highlight_method = highlight_method;
    writer_options.highlight_style = highlight_style;
    writer_options.listings = listings;
    if let Some(dpi) = dpi {
        writer_options.dpi = dpi;
    }
    writer_options.section_divs = request.section_divs;
    if let Some(obfuscation) = email_obfuscation {
        writer_options.email_obfuscation = obfuscation;
    }
    if let Some(prefix) = id_prefix {
        writer_options.identifier_prefix = prefix.into();
    }
    if let Some(division) = top_level_division {
        writer_options.top_level_division = division;
    }
    writer_options.reference_links = request.reference_links;
    if let Some(location) = reference_location {
        writer_options.reference_location = location;
    }
    writer_options.setext_headers = request.setext_headers;
    writer_options.html_q_tags = request.html_q_tags;
    writer_options.incremental = request.incremental;
    writer_options.slide_level = slide_level;
    writer_options.list_of_figures = request.list_of_figures;
    writer_options.list_of_tables = request.list_of_tables;
    if let Some(method) = cite_method {
        writer_options.cite_method = method;
    }
    writer_options.list_tables = request.list_tables;
    if let Some(pos) = figure_caption_position {
        writer_options.figure_caption_position = pos;
    }
    if let Some(pos) = table_caption_position {
        writer_options.table_caption_position = pos;
    }
    for (key, value) in variable_overrides {
        writer_options.variables.insert(key, value);
    }
    if let Some(title_prefix) = request.title_prefix {
        writer_options
            .variables
            .insert("title-prefix", Val::text(title_prefix));
    }
    if !pdf && standalone {
        let renders = formats::writer_with_mode(&to_spec.name, mode)
            .is_some_and(|writer| writer.renders_template());
        if renders {
            writer_options.template = default_template(&to_spec.name, mode, &context)?;
            if writer_options.variables.get("pandoc-version").is_none() {
                writer_options
                    .variables
                    .insert("pandoc-version", Val::text(weavon::PANDOC_VERSION));
            }
        }
    }

    let previous_shadow = context.preserve_office_shadow();
    if mode.is_native() {
        context.set_preserve_office_shadow(
            matches!(from_spec.name.as_str(), "docx" | "pptx") && from_spec.name == to_spec.name,
        );
    }

    let result = run_conversion_pipeline(
        &input,
        mode,
        &from_spec,
        &to_spec,
        &request.to,
        pdf,
        standalone,
        request.preserve_tabs,
        request.main_content,
        request.clean,
        request.base_url.as_deref(),
        request.shift_heading_level_by.unwrap_or(0),
        metadata_overrides,
        reader_options,
        &writer_options,
        &mut context,
    );

    context.office_shadow = None;
    if mode.is_native() {
        context.set_preserve_office_shadow(previous_shadow);
    }

    result.map(|output| (output, context))
}

#[allow(
    clippy::too_many_arguments,
    reason = "the pipeline takes each conversion option of the request as a separate value"
)]
fn run_conversion_pipeline(
    input: &[u8],
    mode: CompatMode,
    from_spec: &weavon_core::FormatSpec,
    to_spec: &weavon_core::FormatSpec,
    raw_to: &str,
    pdf: bool,
    standalone: bool,
    preserve_tabs: bool,
    main_content: bool,
    clean: bool,
    base_url: Option<&str>,
    shift_heading_level_by: i64,
    metadata_overrides: Vec<(String, MetaValue)>,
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
            let is_commonmark = matches!(from, "commonmark" | "gfm" | "commonmark_x");
            if preserve_tabs && is_commonmark {
                reader_options.tab_stop = 0;
            } else if !preserve_tabs && !is_commonmark && !keeps_tabs(from) && from != "json" {
                let stop = usize::try_from(reader_options.tab_stop).unwrap_or(4);
                text = expand_tabs_owned(text, stop, MAX_INPUT_BYTES).ok_or_else(|| {
                    invalid(format!(
                        "expanding tabs makes the input larger than the limit of {MAX_INPUT_BYTES} bytes."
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
            if mode.is_native() && main_content && from == "html" {
                formats::read_html_main_content(&sources, &reader_options, context)?
            } else {
                reader.read(&sources, &reader_options, context)?
            }
        }
    };

    let transform_and_write = || -> Result<Output, Failure> {
        if !reader_options.default_image_extension.is_empty() && is_markdown_reader(from) {
            apply_default_image_extension(&mut doc, &reader_options.default_image_extension);
        }
        for (key, value) in metadata_overrides {
            doc.meta.insert(key, value);
        }
        shift_headings(&mut doc, shift_heading_level_by);
        if mode.is_native() {
            let extensions = reader_options.extensions;
            if extensions.contains(Extension::XInclude) {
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
            if clean || to_spec.name == "llm-markdown" {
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
    matches!(reader, "t2t" | "man" | "tsv" | "mdoc")
}

fn is_markdown_reader(reader: &str) -> bool {
    matches!(
        reader,
        "markdown"
            | "markdown_strict"
            | "markdown_phpextra"
            | "markdown_github"
            | "markdown_mmd"
            | "commonmark"
            | "commonmark_x"
            | "gfm"
    )
}

fn apply_default_image_extension(doc: &mut Pandoc, extension: &str) {
    if extension.is_empty() {
        return;
    }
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

fn convert_metadata_map(
    map: &BTreeMap<String, serde_json::Value>,
) -> Result<Vec<(String, MetaValue)>, Failure> {
    let mut out = Vec::with_capacity(map.len());
    for (key, value) in map {
        out.push((key.clone(), json_to_meta(value, 0)?));
    }
    Ok(out)
}

fn json_to_meta(value: &serde_json::Value, depth: usize) -> Result<MetaValue, Failure> {
    if depth > MAX_NESTING_DEPTH {
        return Err(invalid("metadata nesting is too deep."));
    }
    Ok(match value {
        serde_json::Value::Null => MetaValue::MetaString(Text::default()),
        serde_json::Value::Bool(b) => MetaValue::MetaBool(*b),
        serde_json::Value::Number(n) => MetaValue::MetaString(n.to_string().into()),
        serde_json::Value::String(s) => MetaValue::MetaString(s.as_str().into()),
        serde_json::Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(json_to_meta(item, depth + 1)?);
            }
            MetaValue::MetaList(out)
        }
        serde_json::Value::Object(map) => {
            let mut out = BTreeMap::new();
            for (k, v) in map {
                out.insert(Text::from(k.as_str()), json_to_meta(v, depth + 1)?);
            }
            MetaValue::MetaMap(out)
        }
    })
}

fn convert_variables_map(
    map: &BTreeMap<String, serde_json::Value>,
) -> Result<Vec<(String, Val)>, Failure> {
    let mut out = Vec::with_capacity(map.len());
    for (key, value) in map {
        out.push((key.clone(), json_to_val(value, 0)?));
    }
    Ok(out)
}

fn json_to_val(value: &serde_json::Value, depth: usize) -> Result<Val, Failure> {
    if depth > MAX_NESTING_DEPTH {
        return Err(invalid("variables nesting is too deep."));
    }
    Ok(match value {
        serde_json::Value::Null => Val::Null,
        serde_json::Value::Bool(b) => Val::Bool(*b),
        serde_json::Value::Number(n) => Val::text(n.to_string()),
        serde_json::Value::String(s) => Val::text(s.clone()),
        serde_json::Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(json_to_val(item, depth + 1)?);
            }
            Val::List(out)
        }
        serde_json::Value::Object(map) => {
            let mut out = BTreeMap::new();
            for (k, v) in map {
                out.insert(k.clone(), json_to_val(v, depth + 1)?);
            }
            Val::Map(TemplateContext(out))
        }
    })
}

fn positive_option(name: &str, value: Option<i64>) -> Result<Option<i64>, Failure> {
    match value {
        Some(n) if n < 1 => Err(invalid(format!("{name} must be a positive integer."))),
        other => Ok(other),
    }
}

fn compat_mode(value: Option<&str>) -> Result<CompatMode, Failure> {
    match value {
        None => Ok(CompatMode::Native),
        Some(value) => CompatMode::parse(value)
            .ok_or_else(|| invalid("compat must be \"native\" or \"pandoc-3.14\".")),
    }
}

/// Decodes `math` / `html_math_method`. SVG math is a native feature, so
/// compat mode refuses `svg` / `mathsvg`.
fn math_method(value: Option<&str>, mode: CompatMode) -> Result<HtmlMathMethod, Failure> {
    let Some(raw) = value else {
        return Ok(HtmlMathMethod::MathMl);
    };
    let (name, custom_url) = match raw.split_once(':') {
        Some((name, url)) => (name, Some(url)),
        None => (raw, None),
    };
    match (name, custom_url) {
        ("mathml", None) => Ok(HtmlMathMethod::MathMl),
        ("plain", None) => Ok(HtmlMathMethod::PlainMath),
        ("gladtex", None) => Ok(HtmlMathMethod::GladTex),
        ("mathjax", url) => Ok(HtmlMathMethod::MathJax(
            url.unwrap_or(HtmlMathMethod::DEFAULT_MATHJAX_URL).into(),
        )),
        ("katex", url) => Ok(HtmlMathMethod::KaTex(
            url.unwrap_or(HtmlMathMethod::DEFAULT_KATEX_URL).into(),
        )),
        ("webtex", url) => Ok(HtmlMathMethod::WebTex(
            url.unwrap_or(HtmlMathMethod::DEFAULT_WEBTEX_URL).into(),
        )),
        ("svg" | "mathsvg", None) if mode.is_native() => Ok(HtmlMathMethod::MathSvg),
        ("svg" | "mathsvg", None) => Err(invalid(
            "math \"svg\" needs native mode. Remove compat or set it to \"native\".",
        )),
        _ => Err(invalid(
            "math must be \"plain\", \"mathml\", \"mathjax\", \"katex\", \"webtex\", \"gladtex\", or \"svg\".",
        )),
    }
}

fn wrap_option(value: Option<&str>) -> Result<Option<WrapOption>, Failure> {
    match value {
        None => Ok(None),
        Some("auto") => Ok(Some(WrapOption::WrapAuto)),
        Some("none") => Ok(Some(WrapOption::WrapNone)),
        Some("preserve") => Ok(Some(WrapOption::WrapPreserve)),
        Some(_) => Err(invalid("wrap must be \"auto\", \"none\" or \"preserve\".")),
    }
}

fn email_obfuscation_option(value: Option<&str>) -> Result<Option<ObfuscationMethod>, Failure> {
    match value {
        None => Ok(None),
        Some("none") => Ok(Some(ObfuscationMethod::NoObfuscation)),
        Some("references") => Ok(Some(ObfuscationMethod::ReferenceObfuscation)),
        Some("javascript") => Ok(Some(ObfuscationMethod::JavascriptObfuscation)),
        Some(_) => Err(invalid(
            "email_obfuscation must be \"none\", \"references\" or \"javascript\".",
        )),
    }
}

fn top_level_division_option(value: Option<&str>) -> Result<Option<TopLevelDivision>, Failure> {
    match value {
        None => Ok(None),
        Some("default") => Ok(Some(TopLevelDivision::TopLevelDefault)),
        Some("section") => Ok(Some(TopLevelDivision::TopLevelSection)),
        Some("chapter") => Ok(Some(TopLevelDivision::TopLevelChapter)),
        Some("part") => Ok(Some(TopLevelDivision::TopLevelPart)),
        Some(_) => Err(invalid(
            "top_level_division must be \"default\", \"section\", \"chapter\" or \"part\".",
        )),
    }
}

fn reference_location_option(value: Option<&str>) -> Result<Option<ReferenceLocation>, Failure> {
    match value {
        None => Ok(None),
        Some("block") => Ok(Some(ReferenceLocation::EndOfBlock)),
        Some("section") => Ok(Some(ReferenceLocation::EndOfSection)),
        Some("document") => Ok(Some(ReferenceLocation::EndOfDocument)),
        Some(_) => Err(invalid(
            "reference_location must be \"block\", \"section\" or \"document\".",
        )),
    }
}

fn track_changes_option(value: Option<&str>) -> Result<Option<TrackChanges>, Failure> {
    match value {
        None => Ok(None),
        Some("accept") => Ok(Some(TrackChanges::AcceptChanges)),
        Some("reject") => Ok(Some(TrackChanges::RejectChanges)),
        Some("all") => Ok(Some(TrackChanges::AllChanges)),
        Some(_) => Err(invalid(
            "track_changes must be \"accept\", \"reject\" or \"all\".",
        )),
    }
}

fn cite_method_option(value: Option<&str>) -> Result<Option<CiteMethod>, Failure> {
    match value {
        None => Ok(None),
        Some("citeproc") => Ok(Some(CiteMethod::Citeproc)),
        Some("natbib") => Ok(Some(CiteMethod::Natbib)),
        Some("biblatex") => Ok(Some(CiteMethod::Biblatex)),
        Some(_) => Err(invalid(
            "cite_method must be \"citeproc\", \"natbib\" or \"biblatex\".",
        )),
    }
}

fn caption_position_option(
    name: &str,
    value: Option<&str>,
) -> Result<Option<CaptionPosition>, Failure> {
    match value {
        None => Ok(None),
        Some("above") => Ok(Some(CaptionPosition::CaptionAbove)),
        Some("below") => Ok(Some(CaptionPosition::CaptionBelow)),
        Some(_) => Err(invalid(format!("{name} must be \"above\" or \"below\"."))),
    }
}

fn highlight_options(
    style: Option<&str>,
    listings: bool,
) -> Result<(HighlightMethod, Option<Text>, bool), Failure> {
    match style {
        None if listings => Ok((HighlightMethod::Idiomatic, None, true)),
        None => Ok((
            HighlightMethod::Default,
            Some(Text::from("pygments")),
            false,
        )),
        Some("none") => Ok((HighlightMethod::None, None, listings)),
        Some("default") => Ok((
            HighlightMethod::Default,
            Some(Text::from("pygments")),
            listings,
        )),
        Some("idiomatic") => Ok((HighlightMethod::Idiomatic, None, true)),
        Some(name) => {
            let lower = name.to_ascii_lowercase();
            if HIGHLIGHT_STYLES.contains(&lower.as_str()) {
                Ok((
                    HighlightMethod::Style(lower.as_str().into()),
                    Some(lower.into()),
                    listings,
                ))
            } else {
                Err(invalid(format!(
                    "unknown highlight style \"{name}\". Expected \"none\", \"default\", \"idiomatic\", or a built-in style ({}).",
                    HIGHLIGHT_STYLES.join(", ")
                )))
            }
        }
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
fn pdf_available() -> Result<(), Failure> {
    Ok(())
}

#[cfg(not(feature = "pdf"))]
fn pdf_available() -> Result<(), Failure> {
    Err(invalid(
        "PDF output needs the \"pdf\" feature, and this module does not have it.",
    ))
}

/// Returns the document bytes of `input` or `input_base64`.
fn input_bytes(input: Option<String>, input_base64: Option<&str>) -> Result<Vec<u8>, Failure> {
    match (input, input_base64) {
        (Some(text), None) => {
            check_input("input", text.as_bytes())?;
            Ok(text.into_bytes())
        }
        (None, Some(encoded)) => base64::decode(encoded, MAX_INPUT_BYTES)
            .map_err(|error| invalid(format!("input_base64 {error}."))),
        (Some(_), Some(_)) => Err(invalid("give input or input_base64, not both.")),
        (None, None) => Err(invalid("give input or input_base64.")),
    }
}

/// Decodes the media files and adds them to the media of `context`. Each
/// path is relative, and each part of it is a safe file name. The decoded
/// files together have at most `budget` bytes.
fn add_media(
    media: &BTreeMap<String, String>,
    budget: usize,
    context: &mut Context,
) -> Result<(), Failure> {
    if media.len() > MAX_MEDIA_FILES {
        return Err(invalid(format!(
            "media has more than {MAX_MEDIA_FILES} files."
        )));
    }
    let mut left = budget;
    for (path, encoded) in media {
        if !is_safe_media_path(path) {
            return Err(invalid(format!(
                "the media path \"{path}\" is not a safe relative path."
            )));
        }
        let contents = base64::decode(encoded, left).map_err(|error| match error {
            base64::DecodeError::TooLarge { .. } => invalid(format!(
                "the input and the media files are larger than the limit of {MAX_INPUT_BYTES} bytes."
            )),
            other => invalid(format!("the media file \"{path}\" {other}.")),
        })?;
        left -= contents.len();
        let item = MediaItem {
            mime_type: media_type(path).into(),
            contents,
        };
        context.media.insert(path.as_str(), item);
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
    let mut load = |path: &str| -> Result<String, Error> {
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
            CompileError::Partial(error) => Failure::from(error),
            other => Failure::Convert(format!("the template '{other}' is not valid.")),
        })
}

/// Writes PDF 1.7 with the embedded engine. It runs no program.
#[cfg(feature = "pdf")]
fn write_pdf(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<Vec<u8>, Failure> {
    Ok(weavon_pdf::write_embedded_pdf_from_writer_options(
        doc, options, context,
    )?)
}

#[cfg(not(feature = "pdf"))]
fn write_pdf(
    _doc: &Pandoc,
    _options: &WriterOptions,
    _context: &mut Context,
) -> Result<Vec<u8>, Failure> {
    pdf_available().map(|()| Vec::new())
}

// ---------------------------------------------------------------------------
// Reads in native mode

/// One input document and its format. `None` sniffs the bytes.
struct Document<'a> {
    input: &'a [u8],
    from: Option<&'a str>,
}

/// The source name of an input in messages and lint output.
const SOURCE_NAME: &str = "input";

/// Reads a document in native mode, as the subcommands of the program do.
fn read(
    document: &Document<'_>,
    main_content: bool,
    clean: bool,
    context: &mut Context,
) -> Result<ReadDocument, Failure> {
    Ok(read_bytes(
        document.input,
        SOURCE_NAME,
        document.from,
        main_content,
        clean,
        context,
    )?)
}

// ---------------------------------------------------------------------------
// diff

/// The request of [`diff`].
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DiffRequest {
    old: String,
    new: String,
    from: Option<String>,
    to: Option<String>,
    author: Option<String>,
    date: Option<String>,
    source_date_epoch: Option<i64>,
}

/// Compares two documents in native mode.
///
/// The request fields are: `old`, `new`, `from` (default: sniff each
/// input), `to` (`criticmarkup` (the default), `html`, `markdown`, `json`,
/// `docx` with the `office` feature, or `pdf` with the `pdf` feature),
/// `author`, `date` and `source_date_epoch`.
pub fn diff(request: &[u8]) -> WasmOutput {
    finish(parse(request).and_then(diff_request))
}

fn diff_request(request: DiffRequest) -> Result<Vec<u8>, Failure> {
    check_input("old", request.old.as_bytes())?;
    check_input("new", request.new.as_bytes())?;
    let to = request.to.as_deref().unwrap_or("criticmarkup");
    let (writer, extra) = match to {
        "criticmarkup" => (None, None),
        "html" | "html5" => (Some("html"), None),
        "markdown" | "md" => (Some("markdown"), Some(Extension::XCriticmarkup)),
        "docx" => (Some("docx"), None),
        "json" => (Some("json"), None),
        "pdf" => {
            pdf_available()?;
            (Some("pdf"), None)
        }
        _ => {
            return Err(invalid(format!(
                "unknown diff format \"{to}\". The formats are criticmarkup, html, markdown, docx, json and pdf."
            )));
        }
    };
    let from = format_name(request.from.as_deref());
    let mut context = sandboxed_context(CompatMode::Native, request.source_date_epoch);
    let old = Document {
        input: request.old.as_bytes(),
        from,
    };
    let new = Document {
        input: request.new.as_bytes(),
        from,
    };
    let old = read(&old, false, false, &mut context)?.document;
    let new = match read(&new, false, false, &mut context) {
        Ok(read) => read.document,
        Err(failure) => {
            drop_deep(old);
            return Err(failure);
        }
    };
    let options = DiffOptions {
        author: request.author.map(Into::into),
        date: request.date.map(Into::into),
        ..DiffOptions::default()
    };
    let document = diff_documents(&old, &new, &options).document;
    drop_deep(old);
    drop_deep(new);
    // The embedded engine draws the `insertion` and `deletion` marks as
    // colored, underlined and struck-through text.
    let output = match writer {
        None => Ok(Output::Text(render_criticmarkup_diff(&document).into())),
        Some("pdf") => {
            let mut options = WriterOptions::default();
            options.native_features = true;
            write_pdf(&document, &options, &mut context).map(Output::Binary)
        }
        Some(name) => {
            formats::write_native(&document, name, extra, &mut context).map_err(Failure::from)
        }
    };
    drop_deep(document);
    Ok(match output? {
        Output::Binary(bytes) => bytes,
        Output::Text(mut text) => {
            if !text.ends_with('\n') {
                text.push('\n');
            }
            text.into_string().into_bytes()
        }
    })
}

// ---------------------------------------------------------------------------
// chunk

/// The request of [`chunk`].
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChunkRequest {
    input: String,
    from: Option<String>,
    max_tokens: Option<usize>,
    overlap_tokens: Option<usize>,
    #[serde(default)]
    main_content: bool,
    #[serde(default)]
    clean: bool,
}

/// Splits a document into chunks for retrieval, as JSON Lines.
///
/// The request fields are: `input`, `from`, `max_tokens` (default 512, at
/// most [`MAX_CHUNK_TOKENS`]), `overlap_tokens` (default 64, less than
/// `max_tokens`), `main_content` and `clean`. The chunks together have at
/// most [`MAX_OUTPUT_BYTES`] bytes.
pub fn chunk(request: &[u8]) -> WasmOutput {
    finish(parse(request).and_then(chunk_request))
}

fn chunk_request(request: ChunkRequest) -> Result<Vec<u8>, Failure> {
    check_input("input", request.input.as_bytes())?;
    let defaults = ChunkOptions::default();
    let max_tokens = request
        .max_tokens
        .unwrap_or(defaults.max_tokens)
        .clamp(1, MAX_CHUNK_TOKENS);
    let overlap_tokens = request
        .overlap_tokens
        .unwrap_or(defaults.overlap_tokens)
        .min(max_tokens - 1);
    let options = ChunkOptions {
        max_tokens,
        overlap_tokens,
        ..defaults
    };
    let document = Document {
        input: request.input.as_bytes(),
        from: format_name(request.from.as_deref()),
    };
    let mut context = sandboxed_context(CompatMode::Native, None);
    let loaded = read(&document, request.main_content, request.clean, &mut context)?;
    let chunks = chunk_document(&loaded.document, &options, &mut context);
    drop_deep(loaded.document);
    Ok(chunks_to_jsonl(&chunks?).into_bytes())
}

// ---------------------------------------------------------------------------
// lint

/// The request of [`lint`].
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LintRequest {
    input: String,
    from: Option<String>,
    format: Option<String>,
}

/// Checks a document in native mode.
///
/// The request fields are: `input`, `from` and `format` (`json` (the
/// default), `sarif` or `human`).
pub fn lint(request: &[u8]) -> WasmOutput {
    finish(parse(request).and_then(lint_request))
}

fn lint_request(request: LintRequest) -> Result<Vec<u8>, Failure> {
    check_input("input", request.input.as_bytes())?;
    let name = request.format.as_deref().unwrap_or("json");
    let format = DiagnosticFormat::parse(name).ok_or_else(|| {
        invalid(format!(
            "unknown lint format \"{name}\". The formats are json, sarif and human."
        ))
    })?;
    let document = Document {
        input: request.input.as_bytes(),
        from: format_name(request.from.as_deref()),
    };
    let mut context = sandboxed_context(CompatMode::Native, None);
    let loaded = read(&document, false, false, &mut context)?;
    // The sandbox has no files, so the check of linked files stays off.
    let options = LintOptions::default();
    let findings = lint_document(
        &loaded.document,
        loaded.text.as_deref(),
        &options,
        &mut context,
    );
    drop_deep(loaded.document);
    let sources = context.source_map();
    let text = match format {
        DiagnosticFormat::Human => render_human(&findings, sources, false),
        DiagnosticFormat::Json => render_json(&findings, sources),
        DiagnosticFormat::Sarif => render_sarif(&findings, sources, weavon::WEAVON_VERSION),
    };
    Ok(text.into_bytes())
}
