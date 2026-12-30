use std::collections::BTreeMap;

use serde::Deserialize;
use weavon::document_tools::{AddressedDocument, DEFAULT_TOKENS};
use weavon::formats;
use weavon::lint::{LintOptions, lint_document};
use weavon::pipeline::{ReadDocument, read_bytes};
use weavon::rag::{ChunkOptions, chunk_document, chunks_to_jsonl};
use weavon_ast::diff::{DiffOptions, diff_documents, render_criticmarkup_diff};
use weavon_ast::drop_deep;
use weavon_core::{
    CompatMode, Context, DiagnosticFormat, Extension, FormatId, Output, ProgressEvent, Stage,
    WriterOptions, render_human, render_json, render_sarif,
};

use super::pipeline::{input_bytes, named_input, pdf_available, write_pdf};
use super::{Failure, MAX_CHUNK_TOKENS, format_name, invalid};
use crate::session::Session;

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
    source: Option<&str>,
    main_content: bool,
    clean: bool,
    context: &mut Context,
) -> Result<ReadDocument, Failure> {
    Ok(read_bytes(
        document.input,
        source.unwrap_or(SOURCE_NAME),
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
pub(super) struct DiffRequest {
    old: Option<String>,
    old_base64: Option<String>,
    new: Option<String>,
    new_base64: Option<String>,
    from: Option<String>,
    old_format: Option<String>,
    new_format: Option<String>,
    to: Option<String>,
    author: Option<String>,
    date: Option<String>,
    source_date_epoch: Option<i64>,
}

pub(super) fn diff(request: DiffRequest, session: &mut Session) -> Result<Vec<u8>, Failure> {
    let old_input = named_input("old", request.old, request.old_base64.as_deref(), session)?;
    let new_input = named_input("new", request.new, request.new_base64.as_deref(), session)?;
    let to = request.to.as_deref().unwrap_or("criticmarkup");
    let (writer, extra) = match (FormatId::from_name(to), to) {
        (_, "criticmarkup") => (None, None),
        (Some(FormatId::Html | FormatId::Html5), _) => (Some("html"), None),
        (Some(FormatId::Markdown), _) | (_, "md") => {
            (Some("markdown"), Some(Extension::XCriticmarkup))
        }
        (Some(FormatId::Docx), _) => (Some("docx"), None),
        (Some(FormatId::Json), _) => (Some("json"), None),
        (Some(FormatId::Pdf), _) => {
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
    let mut context = session.context(
        CompatMode::Native,
        request.source_date_epoch,
        BTreeMap::new(),
    );
    let old = Document {
        input: &old_input,
        from: format_name(request.old_format.as_deref()).or(from),
    };
    let new = Document {
        input: &new_input,
        from: format_name(request.new_format.as_deref()).or(from),
    };
    context.report_progress(&ProgressEvent::new(Stage::Read));
    let old = read(&old, Some("old"), false, false, &mut context)?.document;
    let new = match read(&new, Some("new"), false, false, &mut context) {
        Ok(read) => read.document,
        Err(failure) => {
            drop_deep(old);
            return Err(failure);
        }
    };
    context.report_progress(&ProgressEvent::new(Stage::Diff));
    let options = DiffOptions {
        author: request.author.map(Into::into),
        date: request.date.map(Into::into),
        ..DiffOptions::default()
    };
    let document = diff_documents(&old, &new, &options).document;
    drop_deep(old);
    drop_deep(new);
    context.report_progress(&ProgressEvent::new(Stage::Write));
    // The embedded engine draws the `insertion` and `deletion` marks as
    // colored, underlined and struck-through text.
    let output = match writer {
        None => Ok(Output::Text(render_criticmarkup_diff(&document).into())),
        Some(name) if name == FormatId::Pdf => {
            let mut options = WriterOptions::default();
            options.native_features = true;
            weavon_core::set_language_from_meta(&mut context, &document.meta);
            write_pdf(&document, &options, session, &mut context).map(Output::Binary)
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
pub(super) struct ChunkRequest {
    input: Option<String>,
    input_base64: Option<String>,
    from: Option<String>,
    source: Option<String>,
    max_tokens: Option<usize>,
    overlap_tokens: Option<usize>,
    #[serde(default)]
    main_content: bool,
    #[serde(default)]
    clean: bool,
}

pub(super) fn chunk(request: ChunkRequest, session: &mut Session) -> Result<Vec<u8>, Failure> {
    let input = input_bytes(request.input, request.input_base64.as_deref(), session)?;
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
        input: &input,
        from: format_name(request.from.as_deref()),
    };
    let mut context = session.context(CompatMode::Native, None, BTreeMap::new());
    context.report_progress(&ProgressEvent::new(Stage::Read));
    let loaded = read(
        &document,
        request.source.as_deref(),
        request.main_content,
        request.clean,
        &mut context,
    )?;
    let chunks = chunk_document(&loaded.document, &options, &mut context);
    drop_deep(loaded.document);
    Ok(chunks_to_jsonl(&chunks?).into_bytes())
}

// ---------------------------------------------------------------------------
// lint

/// The request of [`lint`].
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LintRequest {
    input: Option<String>,
    input_base64: Option<String>,
    from: Option<String>,
    format: Option<String>,
}

pub(super) fn lint(request: LintRequest, session: &mut Session) -> Result<Vec<u8>, Failure> {
    let input = input_bytes(request.input, request.input_base64.as_deref(), session)?;
    let name = request.format.as_deref().unwrap_or("json");
    let format = DiagnosticFormat::parse(name).ok_or_else(|| {
        invalid(format!(
            "unknown lint format \"{name}\". The formats are json, sarif and human."
        ))
    })?;
    let document = Document {
        input: &input,
        from: format_name(request.from.as_deref()),
    };
    let mut context = session.context(CompatMode::Native, None, BTreeMap::new());
    context.report_progress(&ProgressEvent::new(Stage::Read));
    let loaded = read(&document, None, false, false, &mut context)?;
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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ToolRequest {
    input: Option<String>,
    input_base64: Option<String>,
    from: Option<String>,
    source: Option<String>,
    #[serde(default)]
    main_content: bool,
    #[serde(default)]
    clean: bool,
}

/// Serde does not apply `deny_unknown_fields` to a flattened struct, so this
/// struct repeats the fields of [`ToolRequest`].
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExtractRequest {
    input: Option<String>,
    input_base64: Option<String>,
    from: Option<String>,
    source: Option<String>,
    #[serde(default)]
    main_content: bool,
    #[serde(default)]
    clean: bool,
    address: Option<String>,
    tokens: Option<usize>,
    #[serde(default)]
    envelope: bool,
}

fn read_addressed(
    request: ToolRequest,
    session: &mut Session,
) -> Result<(AddressedDocument, Context), Failure> {
    let input = input_bytes(request.input, request.input_base64.as_deref(), session)?;
    let mut context = session.context(CompatMode::Native, None, BTreeMap::new());
    context.report_progress(&ProgressEvent::new(Stage::Read));
    let document = AddressedDocument::read(
        &input,
        request.source.as_deref(),
        format_name(request.from.as_deref()),
        request.main_content,
        request.clean,
        &mut context,
    )?;
    Ok((document, context))
}

pub(super) fn inspect(request: ToolRequest, session: &mut Session) -> Result<Vec<u8>, Failure> {
    let (document, _) = read_addressed(request, session)?;
    Ok(document.inspect().into_bytes())
}

pub(super) fn extract(request: ExtractRequest, session: &mut Session) -> Result<Vec<u8>, Failure> {
    let document = ToolRequest {
        input: request.input,
        input_base64: request.input_base64,
        from: request.from,
        source: request.source,
        main_content: request.main_content,
        clean: request.clean,
    };
    let (document, mut context) = read_addressed(document, session)?;
    let json = document.extract(
        request.address.as_deref(),
        request.tokens.unwrap_or(DEFAULT_TOKENS),
        request.envelope,
        &mut context,
    )?;
    Ok(json.into_bytes())
}

pub(super) fn check(request: ToolRequest, session: &mut Session) -> Result<Vec<u8>, Failure> {
    let (document, mut context) = read_addressed(request, session)?;
    let diagnostics = lint_document(
        document.document(),
        document.text(),
        &LintOptions::default(),
        &mut context,
    );
    Ok(document
        .check(&diagnostics, context.source_map())
        .into_bytes())
}
