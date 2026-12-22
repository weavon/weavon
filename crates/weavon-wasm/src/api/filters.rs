//! The steps between the reader and the writer that a request asks for.

use serde::Deserialize;
use weavon_ast::{MetaValue, Pandoc, Text};
#[cfg(feature = "lua")]
use weavon_core::WriterOptions;
use weavon_core::{Context, Error, ProgressEvent, ReaderOptions, Stage};
use weavon_wasm_filter::{WasmFilterLimits, run_wasm_filter};

use super::pipeline::part_or_base64;
use super::{ConvertRequest, Failure, invalid};
use crate::session::{DocumentFilter, Session};

/// One entry of the `filters` field of a request.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum FilterStep {
    /// The citation step.
    Citeproc,
    /// A WebAssembly module that reads and writes the Pandoc JSON format.
    Wasm {
        name: Option<String>,
        module_base64: Option<String>,
    },
    /// The text of a Lua filter.
    Lua {
        name: Option<String>,
        source: String,
    },
    /// The callback of the host.
    Host { name: Option<String> },
}

/// A checked step, with its module bytes.
pub(super) enum Step {
    Citeproc,
    Wasm { name: Text, module: Vec<u8> },
    Lua { name: Text, source: String },
    Host { name: Text, index: usize },
}

impl Step {
    fn event(&self) -> ProgressEvent {
        match self {
            Step::Citeproc => ProgressEvent::new(Stage::Citeproc),
            Step::Wasm { name, .. } | Step::Lua { name, .. } | Step::Host { name, .. } => {
                ProgressEvent::new(Stage::Filter).with_message(name.as_str())
            }
        }
    }
}

/// Checks the steps of a request before the reader runs.
pub(super) fn prepare(
    request: &ConvertRequest,
    session: &mut Session,
    budget: &mut usize,
) -> Result<Vec<Step>, Failure> {
    let mut steps = Vec::with_capacity(request.filters.len() + usize::from(request.citeproc));
    for (index, filter) in request.filters.iter().enumerate() {
        let named = |name: &Option<String>, kind: &str| {
            name.as_deref()
                .map_or_else(|| Text::from(format!("{kind} filter {index}")), Text::from)
        };
        steps.push(match filter {
            FilterStep::Citeproc => Step::Citeproc,
            FilterStep::Wasm {
                name,
                module_base64,
            } => Step::Wasm {
                name: named(name, "wasm"),
                module: part_or_base64(
                    &format!("filters/{index}"),
                    module_base64.as_deref(),
                    session,
                    budget,
                )?
                .ok_or_else(|| invalid(format!("the wasm filter {index} has no module.")))?,
            },
            FilterStep::Lua { name, source } => {
                lua_available()?;
                Step::Lua {
                    name: named(name, "lua"),
                    source: source.clone(),
                }
            }
            FilterStep::Host { name } => {
                if session.hooks.filter.is_none() {
                    return Err(invalid("a host filter needs the filter callback."));
                }
                Step::Host {
                    name: named(name, "host"),
                    index,
                }
            }
        });
    }
    if request.citeproc {
        steps.push(Step::Citeproc);
    }
    if steps.iter().any(|step| matches!(step, Step::Citeproc)) {
        citeproc_available()?;
    }
    Ok(steps)
}

/// Returns the metadata that the citation step reads for the `bibliography`,
/// `csl` and `citation_abbreviations` fields.
pub(super) fn citation_metadata(request: &ConvertRequest) -> Vec<(String, MetaValue)> {
    let text = |value: &str| MetaValue::MetaString(value.into());
    let mut fields = Vec::new();
    if !request.bibliography.is_empty() {
        let files = request.bibliography.iter().map(|file| text(file)).collect();
        fields.push(("bibliography".to_owned(), MetaValue::MetaList(files)));
    }
    for (key, value) in [
        ("csl", &request.csl),
        ("citation-abbreviations", &request.citation_abbreviations),
    ] {
        if let Some(value) = value {
            fields.push((key.to_owned(), text(value)));
        }
    }
    fields
}

/// The facts of the conversion that a filter sees.
pub(super) struct FilterScope<'a> {
    pub(super) to: &'a Text,
    pub(super) reader_options: &'a ReaderOptions,
    #[cfg(feature = "lua")]
    pub(super) writer_options: &'a WriterOptions,
}

/// Runs the steps in order.
pub(super) fn run(
    steps: &[Step],
    hook: Option<&mut DocumentFilter>,
    doc: &mut Pandoc,
    scope: &FilterScope<'_>,
    context: &mut Context,
) -> Result<(), Failure> {
    let mut hook = hook;
    for step in steps {
        context.report_progress(&step.event());
        context.check_deadline()?;
        match step {
            Step::Citeproc => run_citeproc(doc, scope.reader_options, context)?,
            Step::Wasm { name, module } => {
                let filtered = run_wasm_filter(
                    module,
                    doc,
                    &[name.clone(), scope.to.clone()],
                    &[],
                    &WasmFilterLimits::default(),
                    context,
                )?;
                replace(doc, filtered);
            }
            Step::Lua { name, source } => run_lua(name, source, doc, scope, context)?,
            Step::Host { name, index } => {
                let failure = |message: &str| Error::Filter {
                    filter: name.clone(),
                    message: message.into(),
                };
                let hook = hook
                    .as_deref_mut()
                    .ok_or_else(|| failure("the host has no filter callback"))?;
                let input = weavon_ast::json::to_json(doc);
                let output = hook(*index, &input).map_err(|message| failure(&message))?;
                let filtered = weavon_ast::json::from_json_with_limit(
                    &output,
                    context.limits.max_nesting_depth,
                )
                .map_err(|error| failure(&error.to_string()))?;
                replace(doc, filtered);
            }
        }
    }
    Ok(())
}

fn replace(doc: &mut Pandoc, filtered: Pandoc) {
    weavon_ast::drop_deep(std::mem::replace(doc, filtered));
}

#[cfg(any(feature = "academic", feature = "all-formats"))]
fn citeproc_available() -> Result<(), Failure> {
    Ok(())
}

#[cfg(not(any(feature = "academic", feature = "all-formats")))]
fn citeproc_available() -> Result<(), Failure> {
    Err(invalid(
        "citeproc needs the \"academic\" feature, and this module does not have it.",
    ))
}

#[cfg(any(feature = "academic", feature = "all-formats"))]
fn run_citeproc(
    doc: &mut Pandoc,
    reader_options: &ReaderOptions,
    context: &mut Context,
) -> Result<(), Failure> {
    use weavon::citeproc::filter::{Hooks, process_citations};

    let mut find = |context: &mut Context, name: &str| {
        context.host().file_exists(name).then(|| name.to_owned())
    };
    let mut yaml =
        |context: &mut Context, text: &str, _: &str| yaml_references(text, reader_options, context);
    process_citations(
        context,
        doc,
        Hooks {
            find_resource: &mut find,
            yaml_references: &mut yaml,
            bib_references: Some(&mut weavon::bibliography_references),
        },
    )?;
    Ok(())
}

/// Reads the `references` of a CSL YAML bibliography, with its texts as
/// Markdown.
#[cfg(any(feature = "academic", feature = "all-formats"))]
fn yaml_references(
    text: &str,
    reader_options: &ReaderOptions,
    context: &mut Context,
) -> weavon_core::Result<Vec<MetaValue>> {
    let reader = weavon::formats::text_reader("markdown")
        .ok_or_else(|| Error::UnknownReader("markdown".into()))?;
    let mut options = reader_options.clone();
    options.extensions = weavon_core::default_extensions("markdown");
    options.standalone = true;
    let body = text.trim();
    let body = body.strip_prefix("---\n").unwrap_or(body);
    let end = match body.lines().next_back() {
        Some("---" | "...") => "\n",
        _ => "\n---\n",
    };
    let source = format!("---\n{body}{end}");
    let mut doc = reader.read(&weavon_core::Sources::from_text(source), &options, context)?;
    Ok(match doc.meta.0.remove("references") {
        Some(MetaValue::MetaList(items)) => items,
        _ => Vec::new(),
    })
}

#[cfg(not(any(feature = "academic", feature = "all-formats")))]
fn run_citeproc(_: &mut Pandoc, _: &ReaderOptions, _: &mut Context) -> Result<(), Failure> {
    citeproc_available()
}

#[cfg(feature = "lua")]
fn lua_available() -> Result<(), Failure> {
    Ok(())
}

#[cfg(not(feature = "lua"))]
fn lua_available() -> Result<(), Failure> {
    Err(invalid(
        "a Lua filter needs the native package. In WebAssembly, use a host filter or a wasm filter.",
    ))
}

/// Runs a Lua filter with the libraries and the limits of the sandbox. It
/// reads files only through the callbacks of the host.
#[cfg(feature = "lua")]
fn run_lua(
    name: &Text,
    source: &str,
    doc: &mut Pandoc,
    scope: &FilterScope<'_>,
    context: &mut Context,
) -> Result<(), Failure> {
    let mut environment = weavon_lua::FilterEnvironment::sandboxed(scope.to.clone());
    environment.readers = weavon::formats::reader;
    environment.writers = weavon::formats::writer;
    environment.reader_options = scope.reader_options.clone();
    environment.writer_options = scope.writer_options.clone();
    let filter = weavon_lua::LuaFilter {
        path: name,
        source: source.as_bytes(),
    };
    Ok(weavon_lua::apply_filter(
        doc,
        &filter,
        &environment,
        context,
    )?)
}

#[cfg(not(feature = "lua"))]
fn run_lua(
    _: &Text,
    _: &str,
    _: &mut Pandoc,
    _: &FilterScope<'_>,
    _: &mut Context,
) -> Result<(), Failure> {
    lua_available()
}
