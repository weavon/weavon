//! The shared conversion pipeline (ADR 34 item 1).
//!
//! [`convert_bytes`] is the one conversion path for the command line, the
//! server and the language bindings. The steps are:
//!
//! 1. Select the input format: `from` with its extension changes (for
//!    example `markdown+smart` or `obsidian`), else content sniffing in
//!    native mode, else `markdown`.
//! 2. Read ([`Stage::Read`]). HTML with `main_content` keeps the main article.
//! 3. In native mode: transclude files ([`Stage::Include`], `x_include`),
//!    draw diagram code blocks (`x_diagrams`, [`crate::diagrams`]), then
//!    number cross-references ([`Stage::Crossref`], `x_crossref`). The
//!    caller runs the citation processor after this function or on its
//!    result, so cross-references always come first.
//! 4. In native mode: clean the tree for a language model (`clean`, or the
//!    `llm-markdown` output), or resolve relative URLs against `base_url`.
//! 5. Write ([`Stage::Write`]).
//!
//! Compat mode skips each native step, so its result is the result of the
//! plain reader and writer.

use weavon_ast::{Pandoc, drop_deep};
use weavon_core::{
    CompatMode, Context, Error, Extension, FormatSpec, Output, ProgressEvent, Reader,
    ReaderOptions, Result, Source, SourceMap, Sources, Stage, WriterOptions, sniff_format,
};

use crate::charts::{ChartOptions, expand_charts};
use crate::crossref::{CrossrefOptions, chapters_from_meta, resolve_crossrefs};
use crate::diagrams::{DiagramOptions, DiagramOutput, expand_diagrams};
use crate::formats;
use crate::include::{IncludeOptions, expand_includes};
use crate::rag::{clean_ast_for_llm, resolve_relative_urls};

/// The settings of [`convert_bytes`].
#[derive(Debug, Clone)]
pub struct PipelineOptions {
    /// The conversion mode.
    pub compat: CompatMode,
    /// The input format with its extension changes, for example
    /// `markdown+smart`. `None` sniffs the bytes in native mode and uses
    /// `markdown` in compat mode.
    pub from: Option<String>,
    /// The output format with its extension changes.
    pub to: String,
    /// The reader settings. Empty extensions mean the extensions of `from`.
    /// The pipeline sets `native_features` from the mode.
    pub reader_options: ReaderOptions,
    /// The writer settings. Empty extensions mean the extensions of `to`.
    /// The pipeline sets `native_features` from the mode.
    pub writer_options: WriterOptions,
    /// HTML input keeps only the main article (`--main-content`).
    pub main_content: bool,
    /// Cleans the tree for a language model (`--clean`).
    pub clean: bool,
    /// The base URL for relative links and images (`--base-url`).
    pub base_url: Option<String>,
    /// Runs `x_include` without the reader extension.
    pub enable_include: bool,
    /// Runs `x_crossref` without the reader extension.
    pub enable_crossref: bool,
    /// The folder for relative include paths. `None` uses the folder of
    /// the source name.
    pub base_dir: Option<String>,
    /// The folder that each included file must be in. `None` uses the
    /// folder of the include paths (`base_dir`).
    pub include_root: Option<String>,
    /// Permits included files outside `include_root`.
    pub allow_include_outside: bool,
    /// Runs `x_diagrams` without the reader extension.
    pub enable_diagrams: bool,
    /// Runs `x_charts` without the reader extension.
    pub enable_charts: bool,
    /// The folder of the diagram cache files. `None` keeps the cache in
    /// memory only.
    pub diagram_cache: Option<String>,
}

impl PipelineOptions {
    /// Returns the settings for a mode and an output format, with all other
    /// settings at their defaults.
    pub fn new(compat: CompatMode, to: impl Into<String>) -> Self {
        PipelineOptions {
            compat,
            from: None,
            to: to.into(),
            reader_options: ReaderOptions::default(),
            writer_options: WriterOptions::default(),
            main_content: false,
            clean: false,
            base_url: None,
            enable_include: false,
            enable_crossref: false,
            base_dir: None,
            include_root: None,
            allow_include_outside: false,
            enable_diagrams: false,
            enable_charts: false,
            diagram_cache: None,
        }
    }
}

impl Default for PipelineOptions {
    /// Native mode with `html` output.
    fn default() -> Self {
        PipelineOptions::new(CompatMode::Native, "html")
    }
}

/// The result of [`convert_bytes`].
#[derive(Debug, Clone)]
pub struct PipelineResult {
    /// The writer output.
    pub output: Output,
    /// The document after each step, before the writer.
    pub document: Pandoc,
    /// The input format that the pipeline used, without extension changes.
    pub resolved_from: String,
    /// The files that `x_include` read, for watch mode and dependency lists.
    pub included_files: Vec<String>,
}

/// Converts input bytes.
///
/// `source_name` is the input path for messages and for relative include
/// paths. `None` means standard input.
///
/// # Errors
///
/// An unknown format gives [`Error::UnknownReader`] or
/// [`Error::UnknownWriter`]. Text input that is not UTF-8 gives
/// [`Error::Utf8Decoding`]. The cancel token gives [`Error::Cancelled`]. A
/// reader, step or writer error stops the conversion.
pub fn convert_bytes(
    bytes: &[u8],
    source_name: Option<&str>,
    options: &PipelineOptions,
    context: &mut Context,
) -> Result<PipelineResult> {
    context.office_shadow = None;
    let mode = options.compat;
    context.set_compat_mode(mode);
    let from_text = match &options.from {
        Some(from) => from.clone(),
        None if mode.is_native() => sniff_format(bytes).format.to_owned(),
        None => "markdown".to_owned(),
    };
    let from_spec = formats::format_spec_with_mode(&from_text, mode);
    let to_spec = formats::format_spec_with_mode(&options.to, mode);
    let previous = context.preserve_office_shadow();
    if mode.is_native() {
        context.set_preserve_office_shadow(
            matches!(from_spec.name.as_str(), "docx" | "pptx") && from_spec.name == to_spec.name,
        );
    }
    let result = convert_with_formats(bytes, source_name, options, context, from_spec, to_spec);
    context.office_shadow = None;
    if mode.is_native() {
        context.set_preserve_office_shadow(previous);
    }
    result
}

fn convert_with_formats(
    bytes: &[u8],
    source_name: Option<&str>,
    options: &PipelineOptions,
    context: &mut Context,
    from_spec: FormatSpec,
    to_spec: FormatSpec,
) -> Result<PipelineResult> {
    let mode = options.compat;
    let from = from_spec.name.to_string();
    context.report_progress(&ProgressEvent::new(Stage::Read));
    context.check_deadline()?;
    // The error names the format without extensions and in lowercase, as
    // Pandoc 3.13 does. So `-f PDF` and `-f pdf+smart` both give `pdf`.
    let reader = formats::reader_with_mode(&from, mode)
        .ok_or_else(|| Error::UnknownReader(weavon_core::shared::text_from(&from)))?;
    let mut reader_options = options.reader_options.clone();
    if reader_options.extensions.is_empty() {
        reader_options.extensions = from_spec.extensions_with_mode(mode)?;
    }
    reader_options.native_features = mode.is_native();
    reader_options.preserve_yaml_types &= mode.is_native();
    let name = source_name.unwrap_or_default();
    let mut doc = match reader {
        Reader::Binary(reader) => reader.read(bytes, &reader_options, context)?,
        Reader::Text(reader) => {
            let sources = Sources(vec![Source {
                name: weavon_core::shared::text_from(name),
                text: weavon_core::shared::text_owned(decode(bytes, name)?),
            }]);
            if mode.is_native() && context.source_map().is_empty() {
                *context.source_map_mut() = SourceMap::from_sources(&sources);
            }
            if mode.is_native() && options.main_content && from == "html" {
                formats::read_html_main_content(&sources, &reader_options, context)?
            } else {
                reader.read(&sources, &reader_options, context)?
            }
        }
    };
    // A failed step drops the tree without recursion, as a deep tree can
    // overflow the stack in the normal recursive drop.
    let mut transform_and_write = || -> Result<_> {
        let mut included_files = Vec::new();
        if mode.is_native() {
            let extensions = reader_options.extensions;
            if options.enable_include || extensions.contains(Extension::XInclude) {
                context.check_deadline()?;
                let include = IncludeOptions {
                    base_dir: options.base_dir.clone(),
                    source_file: source_name.map(str::to_owned),
                    reader_options: reader_options.clone(),
                    root: options.include_root.clone(),
                    allow_outside_root: options.allow_include_outside,
                    ..IncludeOptions::default()
                };
                included_files = expand_includes(&mut doc, &include, context)?;
            }
            if (options.enable_diagrams || extensions.contains(Extension::XDiagrams))
                && let Some(output) = DiagramOutput::for_writer(&to_spec.name)
            {
                context.check_deadline()?;
                let diagrams = DiagramOptions {
                    output,
                    cache_dir: options.diagram_cache.clone(),
                    ..DiagramOptions::default()
                };
                expand_diagrams(&mut doc, &diagrams, context)?;
            }
            if (options.enable_charts || extensions.contains(Extension::XCharts))
                && let Some(output) = DiagramOutput::for_writer(&to_spec.name)
            {
                context.check_deadline()?;
                let charts = ChartOptions {
                    output,
                    base_dir: options.base_dir.clone(),
                    source_file: source_name.map(str::to_owned),
                    root: options.include_root.clone(),
                    allow_outside_root: options.allow_include_outside,
                    ..ChartOptions::default()
                };
                expand_charts(&mut doc, &charts, context)?;
            }
            if options.enable_crossref || extensions.contains(Extension::XCrossref) {
                context.check_deadline()?;
                let crossref = CrossrefOptions {
                    chapters: chapters_from_meta(&doc.meta),
                    number_sections: options.writer_options.number_sections,
                };
                resolve_crossrefs(&mut doc, &crossref, context)?;
            }
            if options.clean || to_spec.name == "llm-markdown" {
                clean_ast_for_llm(&mut doc, options.base_url.as_deref());
            } else if let Some(base) = &options.base_url {
                resolve_relative_urls(&mut doc, base);
            }
        }
        context.report_progress(&ProgressEvent::new(Stage::Write));
        context.check_deadline()?;
        let writer = formats::writer_with_mode(&to_spec.name, mode)
            .ok_or_else(|| Error::UnknownWriter(weavon_core::shared::text_from(&options.to)))?;
        let mut writer_options = options.writer_options.clone();
        if writer_options.extensions.is_empty() {
            writer_options.extensions = to_spec.extensions_with_mode(mode)?;
        }
        writer_options.native_features = mode.is_native();
        let output = writer.write(&doc, &writer_options, context)?;
        Ok((output, included_files))
    };
    match transform_and_write() {
        Ok((output, included_files)) => Ok(PipelineResult {
            output,
            document: doc,
            resolved_from: from,
            included_files,
        }),
        Err(error) => {
            drop_deep(doc);
            Err(error)
        }
    }
}

/// A document that [`read_bytes`] read.
#[derive(Debug)]
pub struct ReadDocument {
    /// The document tree.
    pub document: Pandoc,
    /// The decoded text of a text input, or `None` for a binary input.
    pub text: Option<String>,
}

/// Reads input bytes in native mode, as the subcommands `diff`, `chunk`
/// and `lint` do.
///
/// The steps are: select the format (`from`, else content sniffing), read
/// (HTML with `main_content` keeps the main article), number
/// cross-references when the format has `x_crossref`, and clean the tree
/// for a language model when `clean` is set. The function does not run
/// `x_include` or `x_diagrams`. `source_name` names the input in messages
/// and in the source map of `context`.
///
/// # Errors
///
/// An unknown format gives [`Error::UnknownReader`]. Text input that is not
/// UTF-8 gives [`Error::Utf8Decoding`]. A reader or step error stops the read.
pub fn read_bytes(
    bytes: &[u8],
    source_name: &str,
    from: Option<&str>,
    main_content: bool,
    clean: bool,
    context: &mut Context,
) -> Result<ReadDocument> {
    let mode = CompatMode::Native;
    let spec = from.unwrap_or_else(|| sniff_format(bytes).format);
    let spec = formats::format_spec_with_mode(spec, mode);
    let reader = formats::reader_with_mode(&spec.name, mode)
        .ok_or_else(|| Error::UnknownReader(spec.name.clone()))?;
    let mut options = ReaderOptions::default();
    options.extensions = spec.extensions_with_mode(mode)?;
    options.native_features = true;
    let (mut document, text) = match reader {
        Reader::Binary(reader) => (reader.read(bytes, &options, context)?, None),
        Reader::Text(reader) => {
            let text = decode(bytes, source_name)?;
            let sources = Sources(vec![Source {
                name: weavon_core::shared::text_from(source_name),
                text: weavon_core::shared::text_from(&text),
            }]);
            *context.source_map_mut() = SourceMap::from_sources(&sources);
            let document = if main_content && spec.name == "html" {
                formats::read_html_main_content(&sources, &options, context)?
            } else {
                reader.read(&sources, &options, context)?
            };
            (document, Some(text))
        }
    };
    if options.extensions.contains(Extension::XCrossref) {
        let crossref = CrossrefOptions {
            chapters: chapters_from_meta(&document.meta),
            ..CrossrefOptions::default()
        };
        resolve_crossrefs(&mut document, &crossref, context)?;
    }
    if clean {
        clean_ast_for_llm(&mut document, None);
    }
    Ok(ReadDocument { document, text })
}

/// Decodes UTF-8 or BOM-marked UTF-16/UTF-32 input. A byte order mark at the
/// start is removed, and `\r\n` and lone `\r` line endings are normalized to
/// `\n`. Binary inputs fail with [`Error::InputNotText`].
fn decode(bytes: &[u8], name: &str) -> Result<String> {
    if let Some(decoded) = weavon_core::decode_unicode_bom(bytes) {
        return Ok(normalize_line_endings(&decoded));
    }
    if let Some(format) = weavon_core::detect_binary_format(bytes) {
        return Err(weavon_core::input_not_text_with_format(name, format));
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(normalize_line_endings(
            text.strip_prefix('\u{feff}').unwrap_or(text),
        )),
        Err(error) => {
            let offset = error.valid_up_to();
            Err(Error::Utf8Decoding {
                source: weavon_core::shared::text_from(name),
                offset: offset as u64,
                byte: bytes.get(offset).copied().unwrap_or_default(),
            })
        }
    }
}

fn normalize_line_endings(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(all(test, feature = "format-office", feature = "format-markdown"))]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::Arc;

    use weavon_ast::{Block, Inline};
    use weavon_core::{OfficeFamily, OfficeShadow, SourcePackage, TrackChanges};

    use super::*;

    #[test]
    fn docx_conversion_applies_the_reader_revision_mode() {
        let mut context = Context::pure().with_compat(CompatMode::Native);
        let source = Pandoc {
            blocks: vec![Block::Para(
                [("insertion", "Added"), ("deletion", "Removed")]
                    .into_iter()
                    .map(|(class, text)| {
                        Inline::span(
                            weavon_ast::Attr::new("", vec![class.into()], vec![]),
                            vec![Inline::Str(text.into())],
                        )
                    })
                    .collect(),
            )],
            ..Pandoc::default()
        };
        let writer = formats::writer_with_mode("docx", CompatMode::Native).unwrap();
        let original = writer
            .write(&source, &WriterOptions::default(), &mut context)
            .unwrap()
            .into_bytes();
        let mut options = PipelineOptions::new(CompatMode::Native, "docx");
        options.from = Some("docx".into());
        for (mode, text) in [
            (TrackChanges::AcceptChanges, "Added"),
            (TrackChanges::RejectChanges, "Removed"),
        ] {
            options.reader_options.track_changes = mode;
            let result = convert_bytes(&original, None, &options, &mut context).unwrap();
            let output = result.output.into_bytes();
            let mut markdown = PipelineOptions::new(CompatMode::Native, "markdown");
            markdown.from = Some("docx".into());
            markdown.reader_options.track_changes = TrackChanges::AllChanges;
            let result = convert_bytes(&output, None, &markdown, &mut context).unwrap();
            assert_eq!(
                result.document.blocks,
                [Block::Para(vec![Inline::Str(text.into())])]
            );
        }
    }

    #[test]
    fn conversion_scopes_office_shadow_on_success_and_error() {
        let mut context = Context::pure();
        let mut options = PipelineOptions::new(CompatMode::Native, "docx");
        let input = b"Source paragraph";
        let original = convert_bytes(input, None, &options, &mut context)
            .unwrap()
            .output
            .into_bytes();

        options.from = Some("docx".into());
        options.reader_options.track_changes = TrackChanges::AllChanges;
        let result = convert_bytes(&original, None, &options, &mut context).unwrap();
        assert_eq!(result.output.into_bytes(), original);
        assert!(context.office_shadow.is_none());
        assert!(!context.preserve_office_shadow());

        context.set_preserve_office_shadow(true);
        let cancel = weavon_core::CancelToken::new();
        context.set_cancel_token(Some(cancel.clone()));
        context.set_progress_sink(Some(Arc::new(move |event: &ProgressEvent| {
            if event.stage == Stage::Write {
                cancel.cancel();
            }
        })));
        let invalid = convert_bytes(&original, None, &options, &mut context);
        assert!(matches!(invalid, Err(Error::Cancelled)));
        assert!(context.office_shadow.is_none());
        assert!(context.preserve_office_shadow());

        context.office_shadow = Some(OfficeShadow::new(
            OfficeFamily::Docx,
            Arc::new(SourcePackage::default()),
        ));
        options.from = Some("markdown".into());
        context.set_cancel_token(None);
        context.set_progress_sink(None);
        let next = convert_bytes(b"Next paragraph", None, &options, &mut context).unwrap();
        assert_eq!(
            next.document.blocks,
            vec![Block::Para(vec![
                Inline::Str("Next".into()),
                Inline::Space,
                Inline::Str("paragraph".into())
            ])]
        );
        assert!(context.office_shadow.is_none());
        assert!(context.preserve_office_shadow());
    }
}

#[cfg(all(test, feature = "format-markdown", feature = "format-html"))]
mod crlf_tests {
    #![allow(clippy::unwrap_used)]

    use weavon_ast::Block;

    use super::*;

    #[test]
    fn convert_bytes_normalizes_crlf_and_cr_markdown_headings() {
        let mut context = Context::pure();
        let mut options = PipelineOptions::new(CompatMode::Native, "html");
        options.from = Some("markdown".into());

        for input in [
            &b"# A\r\n\r\n## B\r\n"[..],
            &b"\xEF\xBB\xBF# A\r\n\r\n## B\r\n"[..],
            &b"# A\r\r## B\r"[..],
        ] {
            let result = convert_bytes(input, None, &options, &mut context).unwrap();
            let html = String::from_utf8(result.output.into_bytes()).unwrap();
            assert_eq!(html, "<h1 id=\"a\">A</h1>\n<h2 id=\"b\">B</h2>");
        }
    }

    #[test]
    fn read_bytes_normalizes_crlf_and_preserves_headings() {
        let mut context = Context::pure();
        let read = read_bytes(
            b"# Title\r\n\r\n### Deep\r\n",
            "doc.md",
            Some("markdown"),
            false,
            false,
            &mut context,
        )
        .unwrap();
        assert_eq!(read.text.as_deref(), Some("# Title\n\n### Deep\n"));
        assert!(matches!(
            read.document.blocks.as_slice(),
            [Block::Header(h1), Block::Header(h2)] if h1.0 == 1 && h2.0 == 3
        ));
    }
}
