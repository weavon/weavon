//! The safe operations of the module.
//!
//! Each operation takes the bytes of a JSON request and returns a
//! [`WasmOutput`]. On success, `code` is [`CODE_OK`] and `data` holds the
//! output bytes. On failure, `code` is one of the other `CODE_` constants
//! and `data` holds the UTF-8 JSON object `{"error": "..."}`.
//!
//! Each operation:
//!
//! - gets the callbacks, the limits and the cancel token of its host from a
//!   [`Session`]. With no callback it does not read or write files, use the
//!   network or read the environment;
//! - rejects an input and an output that are larger than the limits of the
//!   session ([`MAX_INPUT_BYTES`] and [`MAX_OUTPUT_BYTES`] in the module);
//! - frees each document tree with [`drop_deep`], so a deep tree does not
//!   overflow the small stack of a WebAssembly module.

#![forbid(unsafe_code)]

use std::any::Any;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use weavon::document_tools::ExtractError;
use weavon_ast::json::JsonWriter;
use weavon_ast::{Pandoc, drop_deep};
use weavon_core::{Context, Error, SniffConfidence, WriterOptions};

use crate::base64;
use crate::session::Session;

mod document;
mod edit;
mod filters;
mod inventory;
mod options;
mod pipeline;
mod template;

use filters::FilterStep;
use pipeline::Conversion;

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
/// The cancel token of the session stopped the operation.
pub const CODE_CANCELLED: i32 = 5;
/// The operation passed its time limit.
pub const CODE_TIMEOUT: i32 = 6;

/// The default byte limit for a WebAssembly document and its other files.
pub const MAX_INPUT_BYTES: usize = 16 << 20;
/// The default byte limit for a JSON request, including base64 and framing.
pub const MAX_REQUEST_BYTES: usize = MAX_INPUT_BYTES * 2;
pub(crate) const INPUT_CEILING: usize = 64 << 20;
/// The default byte limit for a WebAssembly output (32 MiB).
pub const MAX_OUTPUT_BYTES: usize = 32 << 20;
pub(crate) const OUTPUT_CEILING: usize = 64 << 20;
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

    /// Returns the result of an operation that the host cancelled.
    pub fn cancelled() -> Self {
        Self::error(CODE_CANCELLED, &Error::Cancelled.to_string())
    }

    /// Returns the result of an operation that passed its time limit.
    pub fn timeout() -> Self {
        Self::error(CODE_TIMEOUT, &Error::Timeout.to_string())
    }

    /// Returns `true` when the operation succeeded.
    pub fn is_ok(&self) -> bool {
        self.code == CODE_OK
    }

    /// Returns the message of a failed result.
    pub fn message(&self) -> String {
        serde_json::from_slice::<serde_json::Value>(&self.data)
            .ok()
            .and_then(|value| value.get("error")?.as_str().map(str::to_owned))
            .unwrap_or_else(|| String::from_utf8_lossy(&self.data).into_owned())
    }
}

impl From<Error> for WasmOutput {
    fn from(error: Error) -> Self {
        Failure::from(error).into()
    }
}

/// Why an operation failed.
#[derive(Debug)]
enum Failure {
    InvalidArg(String),
    Utf8(String),
    Convert(String),
    Cancelled,
    Timeout,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match error {
            Error::Utf8Decoding {
                source,
                offset,
                byte,
            } => Failure::Utf8(format_utf8_error(&source, offset, byte)),
            Error::Cancelled => Failure::Cancelled,
            Error::Timeout => Failure::Timeout,
            _ => Failure::Convert(error.to_string()),
        }
    }
}

impl From<Failure> for WasmOutput {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::InvalidArg(message) => WasmOutput::error(CODE_INVALID_ARG, &message),
            Failure::Utf8(message) => WasmOutput::error(CODE_UTF8, &message),
            Failure::Convert(message) => WasmOutput::error(CODE_CONVERT, &message),
            Failure::Cancelled => WasmOutput::cancelled(),
            Failure::Timeout => WasmOutput::timeout(),
        }
    }
}

impl From<ExtractError> for Failure {
    fn from(error: ExtractError) -> Self {
        match error {
            ExtractError::Address(message) => Failure::InvalidArg(message),
            ExtractError::Write(error) => Failure::from(error),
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

fn finish(result: Result<Vec<u8>, Failure>, max_bytes: usize) -> WasmOutput {
    match result {
        Ok(bytes) if bytes.len() > max_bytes => WasmOutput::error(
            CODE_CONVERT,
            &format!("the output is larger than the limit of {max_bytes} bytes."),
        ),
        Ok(bytes) => WasmOutput::ok(bytes),
        Err(failure) => failure.into(),
    }
}

#[derive(Deserialize)]
struct InputBudget {
    max_input_bytes: usize,
}

fn conversion_budget(operation: Operation, request: &[u8]) -> Option<usize> {
    if !matches!(operation, Operation::Convert | Operation::ConvertWithLog)
        || request.len() > INPUT_CEILING * 2
    {
        return None;
    }
    let budget = serde_json::from_slice::<InputBudget>(request).ok()?;
    Some(budget.max_input_bytes).filter(|n| (1..=INPUT_CEILING).contains(n))
}

fn check_request(operation: Operation, request: &[u8]) -> Result<(), Failure> {
    if request.len() <= MAX_REQUEST_BYTES {
        return Ok(());
    }
    let limit = conversion_budget(operation, request)
        .map_or(MAX_REQUEST_BYTES, |bytes| MAX_REQUEST_BYTES.max(bytes * 2));
    if request.len() > limit {
        return Err(invalid(format!(
            "the request is larger than the limit of {limit} bytes."
        )));
    }
    Ok(())
}

fn parse<T: DeserializeOwned>(request: &[u8]) -> Result<T, Failure> {
    let text = std::str::from_utf8(request)
        .map_err(|_| Failure::Utf8("the request is not valid UTF-8.".to_owned()))?;
    serde_json::from_str(text).map_err(|error| {
        let message = error.to_string();
        let location = format!(" at line {} column {}", error.line(), error.column());
        let message = message.strip_suffix(&location).unwrap_or(&message);
        invalid(format!("the request is not valid: {message}."))
    })
}

fn check_input(name: &str, input: &[u8], max_bytes: usize) -> Result<(), Failure> {
    if input.len() > max_bytes {
        return Err(invalid(format!(
            "{name} is larger than the limit of {max_bytes} bytes."
        )));
    }
    Ok(())
}

fn too_large(max_bytes: usize) -> Failure {
    invalid(format!(
        "the input and the other files are larger than the limit of {max_bytes} bytes."
    ))
}

/// Copies a request from memory that the host owns. It returns the bytes of
/// `request` and puts the parts into `session`. It checks each size before
/// the first copy, so a request above the limits needs no memory.
///
/// # Errors
///
/// Returns [`CODE_INVALID_ARG`] for a request above its JSON limit or
/// for parts above the limits of `session`.
pub fn copy_request(
    operation: Operation,
    request: &[u8],
    parts: &[(String, &[u8])],
    session: &mut Session,
) -> Result<Vec<u8>, WasmOutput> {
    check_sizes(operation, request, parts, session)?;
    session.parts = parts
        .iter()
        .map(|(name, bytes)| (name.clone(), bytes.to_vec()))
        .collect();
    Ok(request.to_vec())
}

fn check_sizes(
    operation: Operation,
    request: &[u8],
    parts: &[(String, &[u8])],
    session: &Session,
) -> Result<(), Failure> {
    let mut max_bytes = session.max_input_bytes();
    if operation == Operation::SniffFormat {
        check_input("input", request, max_bytes)?;
    } else {
        check_request(operation, request)?;
        if !parts.is_empty()
            && let Some(bytes) = conversion_budget(operation, request)
        {
            max_bytes = session.input_budget(max_bytes as u64, bytes) as usize;
        }
    }
    let documents = if operation == Operation::Diff { 2 } else { 1 };
    let max_total = max_bytes.saturating_mul(documents);
    let mut total = 0_usize;
    for (name, bytes) in parts {
        check_input(name, bytes, max_bytes)?;
        total = total.saturating_add(bytes.len());
    }
    if total > max_total {
        return Err(too_large(max_total));
    }
    Ok(())
}

/// Returns an optional format name. An empty name is no name.
fn format_name(from: Option<&str>) -> Option<&str> {
    from.filter(|name| !name.is_empty())
}

/// An operation of the module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    /// See [`version`].
    Version,
    /// Returns the format names that `from` and `to` accept.
    Formats,
    /// See [`sniff_format`].
    SniffFormat,
    /// See [`convert`].
    Convert,
    /// See [`convert_with_log`].
    ConvertWithLog,
    /// See [`diff`].
    Diff,
    /// See [`chunk`].
    Chunk,
    /// See [`lint`].
    Lint,
    /// See [`inspect`].
    Inspect,
    /// See [`extract`].
    Extract,
    /// See [`check`].
    Check,
    /// See [`edit`].
    Edit,
}

impl Operation {
    /// Each operation and its name.
    pub const ALL: [(&'static str, Operation); 12] = [
        ("version", Operation::Version),
        ("formats", Operation::Formats),
        ("sniff_format", Operation::SniffFormat),
        ("convert", Operation::Convert),
        ("convert_with_log", Operation::ConvertWithLog),
        ("diff", Operation::Diff),
        ("chunk", Operation::Chunk),
        ("lint", Operation::Lint),
        ("inspect", Operation::Inspect),
        ("extract", Operation::Extract),
        ("check", Operation::Check),
        ("edit", Operation::Edit),
    ];

    /// Returns the operation with this name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find_map(|&(known, operation)| (known == name).then_some(operation))
    }
}

/// Runs an operation on the bytes of a request with the callbacks and the
/// limits of `session`. A panic gives [`CODE_PANIC`].
pub fn run(operation: Operation, request: &[u8], session: Session) -> WasmOutput {
    catch_panic(|| Ok(run_operation(operation, request, session))).unwrap_or_else(|error| error)
}

/// Runs `work` and returns a panic in it as an error with [`CODE_PANIC`].
pub fn catch_panic<T>(work: impl FnOnce() -> Result<T, WasmOutput>) -> Result<T, WasmOutput> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|payload| {
        let detail = panic_detail(payload.as_ref());
        Err(WasmOutput::error(
            CODE_PANIC,
            &format!("Weavon stopped on an internal error: {detail}"),
        ))
    })
}

pub(crate) fn panic_detail(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("no message")
}

fn run_operation(operation: Operation, request: &[u8], mut session: Session) -> WasmOutput {
    if !matches!(operation, Operation::SniffFormat | Operation::Version)
        && let Err(error) = check_request(operation, request)
    {
        return error.into();
    }
    let default_max_bytes = session.max_output_bytes();
    let session = &mut session;
    let result = match operation {
        Operation::Version => return version(),
        Operation::Formats => parse(request).and_then(inventory::formats),
        Operation::SniffFormat => sniff_request(request, session),
        Operation::Convert => parse(request)
            .and_then(|request| convert_request(request, session))
            .and_then(|(output, context)| {
                check_pdf_glyphs(&context).map_err(Failure::Convert)?;
                Ok(output.into_bytes())
            }),
        Operation::ConvertWithLog => {
            let result =
                parse(request).and_then(|request| convert_with_log_request(request, session));
            let envelope_limit = default_max_bytes
                .max(session.max_output_bytes())
                .saturating_mul(2);
            return finish(result, envelope_limit);
        }
        Operation::Diff => parse(request).and_then(|request| document::diff(request, session)),
        Operation::Chunk => parse(request).and_then(|request| document::chunk(request, session)),
        Operation::Lint => parse(request).and_then(|request| document::lint(request, session)),
        Operation::Inspect => {
            parse(request).and_then(|request| document::inspect(request, session))
        }
        Operation::Extract => {
            parse(request).and_then(|request| document::extract(request, session))
        }
        Operation::Check => parse(request).and_then(|request| document::check(request, session)),
        Operation::Edit => {
            let result = parse(request).and_then(|request| edit::edit(request, session));
            return finish(result, default_max_bytes.saturating_mul(2));
        }
    };
    finish(result, session.max_output_bytes())
}

// ---------------------------------------------------------------------------
// version and sniff_format

/// Returns the format names that `from` and `to` accept, as
/// `{"input": [...], "output": [...]}`. The request has the field `compat`.
pub fn formats(request: &[u8]) -> WasmOutput {
    run(Operation::Formats, request, Session::wasm())
}

/// Returns the input format of `bytes` as JSON: `{"format": "docx"}`, or
/// `{"format": null}` when no format signature matches.
pub fn sniff_format(bytes: &[u8]) -> WasmOutput {
    run(Operation::SniffFormat, bytes, Session::wasm())
}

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

fn sniff_request(bytes: &[u8], session: &Session) -> Result<Vec<u8>, Failure> {
    check_input("input", bytes, session.max_input_bytes()).map(|()| {
        let found = weavon_core::sniff_format(bytes);
        let format = (found.confidence != SniffConfidence::Fallback).then_some(found.format);
        serde_json::json!({ "format": format })
            .to_string()
            .into_bytes()
    })
}

/// Compares two documents in native mode.
///
/// The request fields are `old` or `old_base64`, `new` or `new_base64`, `from`
/// (default: sniff each input), `old_format`, `new_format`, `to`
/// (`criticmarkup` (the default), `html`, `markdown`, `json`, `docx` with the
/// `office` feature, or `pdf` with the `pdf` feature), `author`, `date` and
/// `source_date_epoch`.
pub fn diff(request: &[u8]) -> WasmOutput {
    run(Operation::Diff, request, Session::wasm())
}

/// Splits a document into chunks for retrieval, as JSON Lines.
///
/// The request fields are `input` or `input_base64`, `from`, `source` (the
/// file name of the input), `max_tokens` (default 512, at most
/// [`MAX_CHUNK_TOKENS`]), `overlap_tokens` (default 64, less than
/// `max_tokens`), `main_content` and `clean`. The chunks together have at
/// most [`MAX_OUTPUT_BYTES`] bytes.
pub fn chunk(request: &[u8]) -> WasmOutput {
    run(Operation::Chunk, request, Session::wasm())
}

/// Checks a document in native mode.
///
/// The request fields are `input` or `input_base64`, `from` and `format`
/// (`json` (the default), `sarif` or `human`).
pub fn lint(request: &[u8]) -> WasmOutput {
    run(Operation::Lint, request, Session::wasm())
}

/// Returns the format, the metadata keys, the outline and the address of
/// each top-level block, as JSON.
///
/// The request has the fields `input` or `input_base64`, `from`, `source`
/// (the source name of the addresses, default `-`), `main_content` and
/// `clean`.
pub fn inspect(request: &[u8]) -> WasmOutput {
    run(Operation::Inspect, request, Session::wasm())
}

/// Returns the text of the document, or of the part at `address`, as JSON.
///
/// The request fields are the fields of [`inspect`], `address` (for example
/// `b2`, `notes.md#h4.2`, `p14/b3` or `Summary/A1:C4`, default the whole
/// document), `tokens` (default 4000) and `envelope` (put the text in an
/// untrusted-content envelope).
pub fn extract(request: &[u8]) -> WasmOutput {
    run(Operation::Extract, request, Session::wasm())
}

/// Checks the document and returns each finding with its address, as JSON.
/// The checks do not read linked files.
///
/// The request fields are the fields of [`inspect`].
pub fn check(request: &[u8]) -> WasmOutput {
    run(Operation::Check, request, Session::wasm())
}

/// Replaces text in a text document or a DOCX package, and returns the new
/// document and its receipt as JSON.
///
/// The request fields are `input` or `input_base64`, `from`, `source`, `old`
/// (the text to find), `new`, `replace_all`, `address` (one block of a text
/// document), `expect_sha256` (the digest of the input) and `track_changes`
/// (`author` and `date` of a tracked change in a DOCX package).
pub fn edit(request: &[u8]) -> WasmOutput {
    run(Operation::Edit, request, Session::wasm())
}

// ---------------------------------------------------------------------------
// convert

/// The request of [`convert`] and [`convert_with_log`].
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConvertRequest {
    max_input_bytes: Option<usize>,
    max_output_bytes: Option<usize>,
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
    template: Option<String>,
    template_name: Option<String>,
    reference_doc_base64: Option<String>,
    #[serde(default)]
    files: BTreeMap<String, String>,
    #[serde(default)]
    filters: Vec<FilterStep>,
    #[serde(default)]
    citeproc: bool,
    #[serde(default)]
    bibliography: Vec<String>,
    csl: Option<String>,
    citation_abbreviations: Option<String>,
    #[serde(default)]
    enable_include: bool,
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
///
/// `max_input_bytes` sets the combined limit for the document and files for
/// this call. The default is 16 MiB and the largest value is 64 MiB. The
/// JSON limit is 32 MiB or twice the input limit, whichever is larger.
/// Larger inputs also allow four times their limit for uncompressed archive
/// contents. `max_output_bytes` sets the output limit for this call. The
/// default is 32 MiB and the largest value is 64 MiB. For
/// [`convert_with_log`], the serialized JSON response allows twice the
/// larger of the default output limit and `max_output_bytes` to cover
/// base64 encoding and log framing.
///
/// These fields run more steps:
///
/// - `template` is the text of a template and makes the output standalone.
///   `template_name` gives the folder and the extension of its partials.
/// - `reference_doc_base64` gives the styles of DOCX, ODT and PPTX output.
/// - `files` maps a path to base64 text. The conversion can read these files,
///   for example a bibliography, a style or a partial.
/// - `filters` is a list of steps that run in order: `{"type": "citeproc"}`,
///   `{"type": "wasm", "module_base64": ...}`, `{"type": "lua", "source":
///   ...}` with the `lua` feature, and `{"type": "host"}` for the callback of
///   the host.
/// - `citeproc` runs the citation step after `filters`. `bibliography`, `csl`
///   and `citation_abbreviations` set the metadata that the step reads.
/// - `enable_include` replaces each include block with its file.
pub fn convert(request: &[u8]) -> WasmOutput {
    run(Operation::Convert, request, Session::wasm())
}

/// Converts a document and returns the output, the Pandoc-compatible `log`,
/// and the Weavon `diagnostics` array.
///
/// The result contains `output` for text formats and `output_base64` for
/// binary formats such as `pdf`, `docx`, and `epub`.
pub fn convert_with_log(request: &[u8]) -> WasmOutput {
    run(Operation::ConvertWithLog, request, Session::wasm())
}

fn convert_with_log_request(
    request: ConvertRequest,
    session: &mut Session,
) -> Result<Vec<u8>, Failure> {
    let (output, context) = convert_request(request, session)?;
    let max_bytes = session.max_output_bytes();
    if output.byte_len() > max_bytes {
        return Err(Failure::Convert(format!(
            "the output is larger than the limit of {max_bytes} bytes."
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
            weavon::log_json::write_log_array(w, context.log(), context.limits.max_nesting_depth);
        });
        w.field("diagnostics", |w| {
            let diagnostics = weavon_core::render_json(context.diagnostics(), context.source_map());
            w.raw(diagnostics.trim_end());
        });
    });
    Ok(writer.into_string().into_bytes())
}

fn convert_request(
    request: ConvertRequest,
    session: &mut Session,
) -> Result<(ConvertedOutput, Context), Failure> {
    let mut conversion = Conversion::new(request, session)?;
    let doc = conversion.read()?;
    let output = conversion.write(&doc, session);
    drop_deep(doc);
    Ok((output?, conversion.context))
}

/// Reads a document for a host that keeps the document tree. The request has
/// the fields of [`convert`], and the tree is the tree that `to` gets.
///
/// # Errors
///
/// Returns the failed result that [`run`] gives for the same request.
pub fn read_document(request: &[u8], mut session: Session) -> Result<Pandoc, WasmOutput> {
    catch_panic(move || {
        check_request(Operation::Convert, request)?;
        parse(request)
            .and_then(|request| Conversion::new(request, &mut session)?.read())
            .map_err(WasmOutput::from)
    })
}

/// Checks PDF output for callers that do not receive diagnostics.
///
/// # Errors
///
/// Returns the missing characters and font guidance when a native PDF substituted glyphs.
pub fn check_pdf_glyphs(context: &Context) -> Result<(), String> {
    if context.compat_mode().is_compat() {
        return Ok(());
    }
    let missing: Vec<_> = context
        .diagnostics()
        .iter()
        .filter(|d| d.code == "W_PDF_GLYPH_MISSING")
        .cloned()
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(weavon_core::render_human(
            &missing,
            context.source_map(),
            false,
        ))
    }
}

/// Sets the default template of the format `writer`, for a host that calls a
/// writer on its own document tree.
///
/// # Errors
///
/// Returns [`CODE_CONVERT`] when the template does not compile.
pub fn set_default_template(
    options: &mut WriterOptions,
    writer: &str,
    context: &mut Context,
) -> Result<(), WasmOutput> {
    template::set_standalone(options, writer, None, context).map_err(WasmOutput::from)
}
