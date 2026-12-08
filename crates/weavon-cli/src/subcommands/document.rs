//! Reading one document for a subcommand, in native mode.
//!
//! The input format is `-f`, else the file extension, else the result of
//! content sniffing. The native steps of the conversion run after the
//! reader: `x_include`, `x_crossref`, and the clean tree of `--clean`.

use std::io::Write;

use weavon::ast::Pandoc;
use weavon::crossref::{CrossrefOptions, chapters_from_meta, resolve_crossrefs};
use weavon::include::{IncludeOptions, expand_includes};
use weavon::rag::{clean_ast_for_llm, resolve_relative_urls};
use weavon::{
    CompatMode, Context, Error, Extension, Extensions, FormatSpec, Reader, ReaderOptions, Result,
    SniffedFormat, Source, SourceMap, Sources, formats, sniff_format,
};

use crate::convert::{decode, format_from_extension};

/// How to read a document.
#[derive(Debug, Clone, Default)]
pub(super) struct LoadOptions {
    /// The input format with extension changes, for example `markdown+x_include`.
    pub(super) from: Option<String>,
    /// HTML input keeps only the main article.
    pub(super) main_content: bool,
    /// Cleans the tree for a language model.
    pub(super) clean: bool,
    /// The base URL of relative links and images.
    pub(super) base_url: Option<String>,
}

/// A document and the facts of its read.
pub(super) struct Loaded {
    /// The document after the native steps.
    pub(super) doc: Pandoc,
    /// The input format.
    pub(super) format: String,
    /// The sniffer result, when the format came from the content.
    pub(super) sniffed: Option<SniffedFormat>,
    /// The reader extensions.
    pub(super) extensions: Extensions,
    /// The text of a text input.
    pub(super) text: Option<String>,
}

/// Returns a context in native mode with the nesting limit of the program.
pub(super) fn native_context() -> Context {
    let offline = crate::native::offline_env_enabled(
        std::env::var(crate::native::OFFLINE_VARIABLE)
            .ok()
            .as_deref(),
    );
    let network = weavon::NetworkPolicy::for_mode(CompatMode::Native, offline);
    let mut context = Context::new(Box::new(weavon::ConfiguredNativeHost::new(network)));
    context.set_compat_mode(CompatMode::Native);
    context.limits.max_nesting_depth = crate::CLI_MAX_NESTING_DEPTH;
    context
}

/// Returns `true` for standard input: no path or `-`.
pub(super) fn is_stdin(path: Option<&str>) -> bool {
    path.is_none_or(|path| path == "-")
}

/// Reads the bytes of a file, or of standard input, up to the input size
/// limit of the context.
pub(super) fn read_bytes(path: Option<&str>, context: &mut Context) -> Result<Vec<u8>> {
    let limit = usize::try_from(context.limits.max_input_size).unwrap_or(usize::MAX);
    match path.filter(|_| !is_stdin(path)) {
        Some(path) => context
            .host()
            .read_file_limited(path, limit)
            .map_err(|error| crate::native::hints::native_io_error(path, &error)),
        None => crate::convert::read_stdin_limited(context.limits.max_input_size),
    }
}

/// Reads a document from a file or from standard input.
pub(super) fn load(
    path: Option<&str>,
    options: &LoadOptions,
    context: &mut Context,
) -> Result<Loaded> {
    let bytes = read_bytes(path, context)?;
    let name = path.filter(|_| !is_stdin(path)).unwrap_or_default();
    load_bytes(&bytes, name, options, context)
}

/// Reads a document from bytes. `name` is the file name, or empty for
/// standard input.
pub(super) fn load_bytes(
    bytes: &[u8],
    name: &str,
    options: &LoadOptions,
    context: &mut Context,
) -> Result<Loaded> {
    let mode = CompatMode::Native;
    let mut sniffed = None;
    let spec = match &options.from {
        Some(spec) => spec.clone(),
        None => match (!name.is_empty())
            .then(|| format_from_extension(name))
            .flatten()
        {
            Some(format) => format.to_owned(),
            None => {
                let found = sniff_format(bytes);
                sniffed = Some(found);
                found.format.to_owned()
            }
        },
    };
    let spec =
        crate::convert::native_format_spec(&spec).unwrap_or_else(|| FormatSpec::parse(&spec));
    let extensions = spec.extensions_with_mode(mode)?;
    let format = spec.name.clone();
    let reader = formats::reader_with_mode(&format, mode)
        .ok_or_else(|| Error::UnknownReader(format.clone()))?;
    let mut reader_options = ReaderOptions::default();
    reader_options.extensions = extensions;
    reader_options.native_features = true;
    let mut text = None;
    let mut doc = match reader {
        Reader::Binary(reader) => reader.read(bytes, &reader_options, context)?,
        Reader::Text(reader) => {
            let content = decode(name, bytes, context)?;
            let sources = Sources(vec![Source {
                name: name.into(),
                text: content.as_str().into(),
            }]);
            text = Some(content);
            if context.source_map().is_empty() {
                *context.source_map_mut() = SourceMap::from_sources(&sources);
            }
            if options.main_content && format == "html" {
                formats::read_html_main_content(&sources, &reader_options, context)?
            } else {
                reader.read(&sources, &reader_options, context)?
            }
        }
    };
    if reader_options.extensions.contains(Extension::XInclude) {
        let include = IncludeOptions {
            source_file: (!name.is_empty()).then(|| name.to_owned()),
            reader_options: reader_options.clone(),
            ..IncludeOptions::default()
        };
        // A transclusion changes the tree at any depth, so the node paths
        // of the source spans are not valid any more.
        if !expand_includes(&mut doc, &include, context)?.is_empty() {
            context.span_table_mut().clear();
        }
    }
    if reader_options.extensions.contains(Extension::XCrossref) {
        let crossref = CrossrefOptions {
            chapters: chapters_from_meta(&doc.meta),
            ..CrossrefOptions::default()
        };
        resolve_crossrefs(&mut doc, &crossref, context)?;
    }
    if options.clean {
        clean_ast_for_llm(&mut doc, options.base_url.as_deref());
    } else if let Some(base) = &options.base_url {
        resolve_relative_urls(&mut doc, base);
    }
    Ok(Loaded {
        doc,
        format: format.into_string(),
        sniffed,
        extensions: reader_options.extensions,
        text,
    })
}

/// Returns the kind of each top-level block.
/// Writes the output to a file, or to standard output for no path or `-`.
pub(super) fn write_output(path: Option<&str>, bytes: &[u8]) -> Result<()> {
    match path.filter(|path| *path != "-") {
        Some(path) => {
            if let Some(parent) = std::path::Path::new(path).parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent).map_err(|error| {
                    weavon::error::io_error(&parent.to_string_lossy(), "createDirectory", &error)
                })?;
            }
            std::fs::write(path, bytes)
                .map_err(|error| weavon::error::io_error(path, "withFile", &error))
        }
        None => crate::write_stdout(bytes),
    }
}

/// Writes a line to standard error. A failed write does not stop the
/// subcommand.
pub(super) fn note(text: &str) {
    let _ = writeln!(std::io::stderr(), "{text}");
}
