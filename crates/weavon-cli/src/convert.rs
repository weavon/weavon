//! The conversion: read the inputs, call the reader, change the document,
//! call the writer and write the output.

pub(crate) mod clipper;
mod input;
mod metadata;
pub(crate) mod native_steps;
#[cfg(test)]
mod resource_tests;
mod resources;
#[cfg(test)]
mod tests;

pub use crate::template::{TemplateCandidate, clean_template, template_candidates};
pub(crate) use clipper::is_http_url;
pub(crate) use input::{check_utf8, native_format_spec, read_stdin_limited};
pub use input::{decode, expand_tabs, format_from_extension};
pub(crate) use metadata::yaml_references;
#[cfg(feature = "lua")]
pub(crate) use metadata::{run_lua_citeproc, with_lua_citation_hooks};
pub(crate) use resources::read_syntax_definition_paths;
pub use resources::{
    SandboxHost, check_highlight_style, data_file, data_path, print_highlight_style,
    resource_candidates,
};
use weavon::ast::SortCold as _;

use std::io::{BufWriter, IsTerminal, Write as _};
use std::path::Path;

use weavon::ast::{Block, Inline, MetaValue, Pandoc};
use weavon::error::io_error;
use weavon::{
    Context, Error, Extension, HighlightMethod, LogMessage, Output, ReaderOptions, Result,
    Verbosity, WrapOption, WriterOptions, formats,
};

use crate::lua::ScriptKind;
use crate::settings::{Eol, Filter, Settings};
use crate::subsystem;
use crate::subsystem::Subsystem;
use crate::template::{Includes, TemplateFiles, TemplateText, find_template};
use input::{
    InputReader, RawInput, format_spec, guess_format, guess_output_format, input_files,
    read_inputs, reader_options,
};
use metadata::{
    Phase, add_citation_metadata, apply_metadata, document_language, load_translations,
    metadata_options, read_metadata_files, reader_language, run_citeproc,
};
use resources::{
    abbreviations, extract_media, load_highlight_theme, read_epub_metadata, read_include,
    read_sandbox_named_files, read_syntax_definitions,
};

/// Returns the error of Pandoc for a failed write of a file. The system
/// refuses to open a folder for a write, so GHC gives the system text
/// `Is a directory`; for a read, GHC gives its own text `is a directory`.
fn write_error(path: &str, operation: &str, error: &std::io::Error) -> Error {
    if error.kind() == std::io::ErrorKind::IsADirectory
        || (cfg!(windows) && Path::new(path).is_dir())
    {
        Error::Io(
            weavon_data::concat4(
                path,
                ": ",
                operation,
                ": inappropriate type (Is a directory)",
            )
            .into(),
        )
    } else {
        io_error(path, operation, error)
    }
}

/// Removes each `SoftBreak` whose neighbours, as plain text, end and start
/// with an East Asian wide character (the extension
/// `east_asian_line_breaks`), in each list of inlines of the document.
fn remove_east_asian_line_breaks(doc: &mut Pandoc) {
    struct Breaks;
    impl weavon::ast::walk::VisitorMut for Breaks {
        fn inlines(&mut self, inlines: &mut Vec<Inline>) {
            let wide = |c: Option<char>| c.is_some_and(|c| weavon_layout::char_width(c) == 2);
            let text = |inline: &Inline| weavon::shared::stringify(std::slice::from_ref(inline));
            // A removal does not change the neighbours of another break, so
            // each break is judged on the list as the reader made it.
            let remove: Vec<bool> = (0..inlines.len())
                .map(|i| {
                    matches!(inlines[i], Inline::SoftBreak)
                        && i > 0
                        && inlines.get(i + 1).is_some_and(|next| {
                            wide(text(&inlines[i - 1]).chars().next_back())
                                && wide(text(next).chars().next())
                        })
                })
                .collect();
            let mut index = 0;
            inlines.retain(|_| {
                let keep = !remove[index];
                index += 1;
                keep
            });
        }
    }
    weavon::ast::walk::walk_mut(doc, &mut Breaks);
}

/// Changes the level of each heading. A heading below level 1 becomes a paragraph.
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
    weavon::ast::walk::walk_blocks_mut(doc, |block| {
        crate::steps::count(1);
        if let Block::Header(b) = block {
            let (level, _, inlines) = &mut **b;
            // Haskell `Int` addition wraps around, so a very large shift gives a paragraph.
            let new_level = level.wrapping_add(by);
            if new_level < 1 {
                *block = Block::Para(std::mem::take(inlines));
            } else {
                *level = new_level;
            }
        }
    });
}

/// Removes the leading headings that shift to level zero. The last supplies the title.
fn take_leading_title(blocks: &mut Vec<Block>, by: i64) -> Option<MetaValue> {
    let leading = blocks
        .iter()
        .take_while(|block| matches!(block, Block::Header(b) if b.0.wrapping_add(by) == 0))
        .count();
    crate::steps::count(leading);
    match blocks.drain(..leading).next_back() {
        Some(Block::Header(b)) => {
            let (_, _, inlines) = *b;
            Some(MetaValue::MetaInlines(inlines))
        }
        _ => None,
    }
}

/// Builds the writer options from the settings. The caller adds the
/// syntax definitions after it reads them.
fn writer_options(settings: &Settings, extensions: weavon::Extensions) -> WriterOptions {
    let mut options = WriterOptions::default();
    options.extensions = extensions;
    options.native_features = settings.native.mode.is_native();
    options.tab_stop = settings.tab_stop;
    options.table_of_contents = settings.toc;
    options.list_of_figures = settings.lof;
    options.list_of_tables = settings.lot;
    options.incremental = settings.incremental;
    options.html_math_method = settings.html_math_method.clone();
    options.number_sections = settings.number_sections;
    options.number_offset = settings.number_offset.clone();
    options.section_divs = settings.section_divs;
    options.reference_links = settings.reference_links;
    options.dpi = settings.dpi;
    options.wrap_text = settings.wrap;
    options.columns = settings.columns;
    options.email_obfuscation = settings.email_obfuscation;
    options.identifier_prefix = settings.identifier_prefix.as_str().into();
    options.cite_method = settings.cite_method;
    options.html_q_tags = settings.html_q_tags;
    options.slide_level = settings.slide_level;
    options.top_level_division = settings.top_level_division;
    options.highlight_method = match settings.syntax_highlighting.as_str() {
        "default" => HighlightMethod::Default,
        "idiomatic" => HighlightMethod::Idiomatic,
        "none" => HighlightMethod::None,
        style => HighlightMethod::Style(style.into()),
    };
    options.listings = settings.syntax_highlighting == "idiomatic";
    options.highlight_style = match settings.syntax_highlighting.as_str() {
        "none" | "idiomatic" => None,
        "default" => Some("pygments".into()),
        style => Some(style.into()),
    };
    options.setext_headers = settings.setext_headings;
    options.list_tables = settings.list_tables;
    options.epub_subdirectory = settings.epub_subdirectory.as_str().into();
    options.epub_fonts = settings
        .epub_fonts
        .iter()
        .map(|s| s.as_str().into())
        .collect();
    options.epub_title_page = settings.epub_title_page;
    options.split_level = settings.split_level;
    options.chunk_template = settings.chunk_template.as_str().into();
    options.toc_depth = settings.toc_depth;
    options.reference_doc = settings.reference_doc.as_deref().map(Into::into);
    options.reference_location = settings.reference_location;
    options.figure_caption_position = settings.figure_caption_position;
    options.table_caption_position = settings.table_caption_position;
    options.prefer_ascii = settings.ascii;
    options.link_images = settings.link_images;
    options
}

/// Writes the log file in the JSON form of Pandoc.
fn write_log(path: &str, messages: &[LogMessage]) -> Result<()> {
    std::fs::write(path, log_text(messages))
        .map_err(|error| write_error(path, "withBinaryFile", &error))
}

/// Returns the log in the form of Pandoc: a JSON array with an indentation
/// of 4 spaces and no final newline. Each record has `type`, `verbosity`,
/// the fields of the message kind, and `pretty` (I-CLI-10).
pub fn log_text(messages: &[LogMessage]) -> String {
    use weavon::ast::json::JsonWriter;
    if messages.is_empty() {
        return "[]".to_owned();
    }
    enum LogVal<'a> {
        Str(&'a str),
        Owned(String),
        I64(i64),
        U64(u64),
        Strs(&'a [weavon::ast::Text]),
        /// A Pandoc JSON value, written as `aeson-pretty` writes it.
        Json(String),
        /// An object with `source`, `line` and `column`.
        Pos(&'a weavon::SourcePos),
    }
    /// The Pandoc JSON of a block or inline in `show` form, else the text
    /// itself when the writer cut it with `...`.
    fn shown_ast<'a, T: weavon::ast::json::ToJson>(
        shown: &'a str,
        read: fn(&str, usize) -> Option<T>,
    ) -> LogVal<'a> {
        read(shown, crate::CLI_MAX_NESTING_DEPTH).map_or(LogVal::Str(shown), |node| {
            LogVal::Json(weavon::ast::json::value_to_json(&node))
        })
    }
    fn pos_fields<'a>(
        contents: Option<&'a str>,
        pos: &'a weavon::SourcePos,
    ) -> Vec<(&'static str, LogVal<'a>)> {
        let mut fields = Vec::with_capacity(4);
        if let Some(contents) = contents {
            fields.push(("contents", LogVal::Str(contents)));
        }
        fields.push(("source", LogVal::Str(&pos.source)));
        fields.push(("line", LogVal::U64(u64::from(pos.line))));
        fields.push(("column", LogVal::U64(u64::from(pos.column))));
        fields
    }
    let mut writer = JsonWriter::pretty(4);
    writer.array(|w| {
        for message in messages {
            let (kind, mut fields): (&str, Vec<(&str, LogVal<'_>)>) = match message {
                LogMessage::NotUtf8Encoded(source) => {
                    ("NotUTF8Encoded", vec![("source", LogVal::Str(source))])
                }
                LogMessage::CouldNotDeduceFormat(extensions, format) => (
                    "CouldNotDeduceFormat",
                    vec![
                        ("extensions", LogVal::Strs(extensions)),
                        ("format", LogVal::Str(format)),
                    ],
                ),
                LogMessage::LoadedResource(original, found) => (
                    "LoadedResource",
                    vec![("for", LogVal::Str(original)), ("from", LogVal::Str(found))],
                ),
                LogMessage::NoTitleElement(fallback) => {
                    ("NoTitleElement", vec![("fallback", LogVal::Str(fallback))])
                }
                LogMessage::NoLangSpecified => ("NoLangSpecified", Vec::new()),
                LogMessage::InvalidLang(lang) => ("InvalidLang", vec![("lang", LogVal::Str(lang))]),
                LogMessage::RunningFilter(path) => {
                    ("RunningFilter", vec![("path", LogVal::Str(path))])
                }
                LogMessage::FilterCompleted(path, ms) => (
                    "FilterCompleted",
                    vec![
                        ("path", LogVal::Str(path)),
                        ("milliseconds", LogVal::Owned(ms.to_string())),
                    ],
                ),
                LogMessage::Deprecated(thing, detail) => (
                    "Deprecated",
                    vec![
                        ("message", LogVal::Str(detail)),
                        ("thing", LogVal::Str(thing)),
                    ],
                ),
                LogMessage::NoTranslation(term) => {
                    ("NoTranslation", vec![("term", LogVal::Str(term))])
                }
                LogMessage::CouldNotLoadTranslations(lang, detail) => (
                    "CouldNotLoadTranslations",
                    vec![
                        ("message", LogVal::Str(detail)),
                        ("lang", LogVal::Str(lang)),
                    ],
                ),
                LogMessage::CiteprocWarning(detail) => {
                    ("CiteprocWarning", vec![("message", LogVal::Str(detail))])
                }
                LogMessage::CouldNotFetchResource(path, detail) => (
                    "CouldNotFetchResource",
                    vec![
                        ("message", LogVal::Str(detail)),
                        ("path", LogVal::Str(path)),
                    ],
                ),
                LogMessage::CouldNotDetermineImageSize(path, detail) => (
                    "CouldNotDetermineImageSize",
                    vec![
                        ("message", LogVal::Str(detail)),
                        ("path", LogVal::Str(path)),
                    ],
                ),
                LogMessage::CouldNotConvertImage(path, detail) => (
                    "CouldNotConvertImage",
                    vec![
                        ("message", LogVal::Str(detail)),
                        ("path", LogVal::Str(path)),
                    ],
                ),
                LogMessage::Fetching(path) => ("Fetching", vec![("path", LogVal::Str(path))]),
                LogMessage::Extracting(path) => ("Extracting", vec![("path", LogVal::Str(path))]),
                LogMessage::CouldNotDetermineMimeType(path) => (
                    "CouldNotDetermineMimeType",
                    vec![("path", LogVal::Str(path))],
                ),
                LogMessage::NoteDefinedButNotUsed(key, pos) => {
                    let mut fields = pos_fields(None, pos);
                    fields.push(("key", LogVal::Str(key)));
                    ("NoteDefinedButNotUsed", fields)
                }
                LogMessage::SkippedContent(contents, pos) => {
                    ("SkippedContent", pos_fields(Some(contents), pos))
                }
                LogMessage::DuplicateLinkReference(contents, pos) => {
                    ("DuplicateLinkReference", pos_fields(Some(contents), pos))
                }
                LogMessage::DuplicateNoteReference(contents, pos) => {
                    ("DuplicateNoteReference", pos_fields(Some(contents), pos))
                }
                LogMessage::DuplicateIdentifier(contents, pos) => {
                    ("DuplicateIdentifier", pos_fields(Some(contents), pos))
                }
                LogMessage::ReferenceNotFound(contents, pos) => {
                    ("ReferenceNotFound", pos_fields(Some(contents), pos))
                }
                LogMessage::CircularReference(contents, pos) => {
                    ("CircularReference", pos_fields(Some(contents), pos))
                }
                LogMessage::UndefinedToggle(contents, pos) => {
                    ("UndefinedToggle", pos_fields(Some(contents), pos))
                }
                LogMessage::ParsingUnescaped(contents, pos) => {
                    ("ParsingUnescaped", pos_fields(Some(contents), pos))
                }
                LogMessage::CouldNotLoadIncludeFile(path, pos) => {
                    let mut fields = vec![("path", LogVal::Str(path))];
                    fields.extend(pos_fields(None, pos));
                    ("CouldNotLoadIncludeFile", fields)
                }
                LogMessage::CouldNotParseIncludeFile(path, pos) => {
                    let mut fields = vec![("path", LogVal::Str(path))];
                    fields.extend(pos_fields(None, pos));
                    ("CouldNotParseIncludeFile", fields)
                }
                LogMessage::MacroAlreadyDefined(name, pos) => {
                    let mut fields = vec![("name", LogVal::Str(name))];
                    fields.extend(pos_fields(None, pos));
                    ("MacroAlreadyDefined", fields)
                }
                LogMessage::ScriptingInfo(detail, pos) => {
                    let mut fields = vec![("message", LogVal::Str(detail))];
                    if let Some(pos) = pos {
                        fields.extend(pos_fields(None, pos));
                    }
                    ("ScriptingInfo", fields)
                }
                LogMessage::ScriptingWarning(detail, pos) => {
                    let mut fields = vec![("message", LogVal::Str(detail))];
                    if let Some(pos) = pos {
                        fields.extend(pos_fields(None, pos));
                    }
                    ("ScriptingWarning", fields)
                }
                LogMessage::YamlWarning(pos, detail) => {
                    let mut fields = vec![("message", LogVal::Str(detail))];
                    fields.extend(pos_fields(None, pos));
                    ("YamlWarning", fields)
                }
                LogMessage::CouldNotConvertTexMath(input, detail) => (
                    "CouldNotConvertTeXMath",
                    vec![
                        ("contents", LogVal::Str(input)),
                        ("message", LogVal::Str(detail)),
                    ],
                ),
                LogMessage::IgnoredElement(element) => {
                    ("IgnoredElement", vec![("contents", LogVal::Str(element))])
                }
                LogMessage::InlineNotRendered(shown) => (
                    "InlineNotRendered",
                    vec![("contents", shown_ast(shown, weavon_native::read_inline))],
                ),
                LogMessage::BlockNotRendered(shown) => (
                    "BlockNotRendered",
                    vec![("contents", shown_ast(shown, weavon_native::read_block))],
                ),
                LogMessage::DocxParserWarning(detail) => {
                    ("DocxParserWarning", vec![("contents", LogVal::Str(detail))])
                }
                LogMessage::PowerpointTemplateWarning(detail) => (
                    "PowerpointTemplateWarning",
                    vec![("contents", LogVal::Str(detail))],
                ),
                LogMessage::IgnoredIoError(detail) => {
                    ("IgnoredIOError", vec![("contents", LogVal::Str(detail))])
                }
                LogMessage::CouldNotParseCss(detail) => {
                    ("CouldNotParseCSS", vec![("message", LogVal::Str(detail))])
                }
                LogMessage::CouldNotHighlight(detail) => {
                    ("CouldNotHighlight", vec![("message", LogVal::Str(detail))])
                }
                LogMessage::MissingCharacter(character) => (
                    "MissingCharacter",
                    vec![("message", LogVal::Str(character))],
                ),
                LogMessage::UnusualConversion(detail) => {
                    ("UnusualConversion", vec![("message", LogVal::Str(detail))])
                }
                LogMessage::UnexpectedXmlElement(element, parent) => (
                    "UnexpectedXmlElement",
                    vec![
                        ("element", LogVal::Str(element)),
                        ("parent", LogVal::Str(parent)),
                    ],
                ),
                LogMessage::UnknownOrgExportOption(option) => (
                    "UnknownOrgExportOption",
                    vec![("option", LogVal::Str(option))],
                ),
                LogMessage::AtxHeadingInLhs(level, text) => (
                    "ATXHeadingInLHS",
                    vec![
                        ("level", LogVal::I64(*level)),
                        ("contents", LogVal::Str(text)),
                    ],
                ),
                LogMessage::EnvironmentVariableUndefined(name) => (
                    "EnvironmentVariableUndefined",
                    vec![("variable", LogVal::Str(name))],
                ),
                LogMessage::DuplicateAttribute(attribute, value) => (
                    "DuplicateAttribute",
                    vec![
                        ("attribute", LogVal::Str(attribute)),
                        ("value", LogVal::Str(value)),
                    ],
                ),
                LogMessage::MakePdfInfo(description, detail) => (
                    "MakePDFInfo",
                    vec![
                        ("description", LogVal::Str(description)),
                        ("contents", LogVal::Str(detail)),
                    ],
                ),
                LogMessage::MakePdfWarning(detail) => {
                    ("MakePDFWarning", vec![("message", LogVal::Str(detail))])
                }
                LogMessage::UnclosedDiv(open, close) => (
                    "UnclosedDiv",
                    vec![
                        ("openpos", LogVal::Pos(open)),
                        ("closepos", LogVal::Pos(close)),
                    ],
                ),
                LogMessage::UnsupportedCodePage(codepage) => (
                    "UnsupportedCodePage",
                    vec![("codepage", LogVal::I64(*codepage))],
                ),
            };
            fields.push(("pretty", LogVal::Owned(message.text().into())));
            // The key order of `encodeLogMessages` in Pandoc: these keys
            // first, then the other keys in code point order.
            const KEY_ORDER: [&str; 6] =
                ["contents", "message", "path", "source", "line", "column"];
            fields.sort_cold_by_key(|&(name, _)| {
                (
                    KEY_ORDER
                        .iter()
                        .position(|key| *key == name)
                        .unwrap_or(KEY_ORDER.len()),
                    name,
                )
            });
            w.item(|w| {
                w.object(|w| {
                    w.field_str("type", kind)
                        .field_str("verbosity", message.level().label());
                    for (name, value) in &fields {
                        match value {
                            LogVal::Str(text) => {
                                w.field_str(name, text);
                            }
                            LogVal::Owned(text) => {
                                w.field_str(name, text);
                            }
                            LogVal::I64(n) => {
                                w.field_i64(name, *n);
                            }
                            LogVal::U64(n) => {
                                w.field_u64(name, *n);
                            }
                            LogVal::Pos(pos) => {
                                w.field(name, |w| {
                                    w.object(|w| {
                                        w.field_str("source", &pos.source)
                                            .field_u64("line", u64::from(pos.line))
                                            .field_u64("column", u64::from(pos.column));
                                    });
                                });
                            }
                            LogVal::Json(json) => {
                                let depth = weavon::ast::json::nesting_depth(json) + 1;
                                match weavon::ast::json::parse_value(json, depth) {
                                    Ok(tape) => {
                                        w.field(name, |w| {
                                            w.aeson_value(tape.root());
                                        });
                                    }
                                    Err(_) => {
                                        w.field_raw(name, json);
                                    }
                                }
                            }
                            LogVal::Strs(items) => {
                                w.field(name, |w| {
                                    w.array(|w| {
                                        for item in *items {
                                            w.item_str(item);
                                        }
                                    });
                                });
                            }
                        }
                    }
                });
            });
        }
    });
    writer.into_string()
}

/// Returns the folders of the image check of `--loss-report`: the resource
/// path, then the folder of the first input file.
fn media_dirs(settings: &Settings, inputs: &[String]) -> Vec<String> {
    let mut dirs: Vec<String> = settings.resource_path.iter().cloned().collect();
    if let Some(input) = inputs
        .first()
        .filter(|input| *input != "-" && !is_http_url(input))
    {
        let parent = Path::new(input)
            .parent()
            .map(|parent| parent.to_string_lossy().into_owned())
            .filter(|parent| !parent.is_empty())
            .unwrap_or_else(|| ".".to_owned());
        if !dirs.contains(&parent) {
            dirs.push(parent);
        }
    }
    dirs
}

fn supports_embed_resources(name: &str) -> bool {
    matches!(
        name,
        "html" | "html4" | "html5" | "revealjs" | "s5" | "slidy" | "slideous" | "dzslides"
    )
}

/// The output formats that use the HTML template fields.
fn is_html_format(name: &str) -> bool {
    name == "chunkedhtml" || supports_embed_resources(name)
}

/// The output formats that are not text.
fn is_binary_format(name: &str) -> bool {
    matches!(
        name,
        "chunkedhtml" | "docx" | "odt" | "epub" | "epub2" | "epub3" | "pptx" | "pdf" | "xlsx"
    )
}

#[cold]
#[inline(never)]
fn terminal_output_error(format: &str) -> Error {
    Error::App(
        weavon_data::concat3(
            "Cannot write ",
            format,
            " output to terminal.\n\
         Specify an output file using the -o option, or use '-o -' to force output to stdout.",
        )
        .into(),
    )
}

/// Runs the conversion with the settings and the input files of the command
/// line. The conversion runs on its own thread with the stack that the
/// nesting limit of the program needs, so the stack of the caller is safe.
pub fn run(settings: Settings, positional: Vec<String>) -> Result<()> {
    std::thread::Builder::new()
        .stack_size(crate::CONVERSION_STACK_BYTES)
        .spawn(move || run_with(settings, positional, RunHooks::default()))
        .map_err(|error| {
            Error::ShouldNeverHappen(format!("The conversion thread: {error}").into())
        })?
        .join()
        .unwrap_or_else(|_| {
            Err(Error::ShouldNeverHappen(
                "The conversion thread stopped.".into(),
            ))
        })
}

/// Runs the one conversion of a `weavon` process on the thread of the
/// caller. The process ends after it, so the document is not freed.
pub(crate) fn run_once(settings: Settings, positional: Vec<String>) -> Result<()> {
    let hooks = RunHooks {
        process_exits: true,
        ..RunHooks::default()
    };
    run_with(settings, positional, hooks)
}

/// Callback invoked on the converted document and context before writing.
pub(crate) type PostProcessHook<'a> = &'a mut dyn FnMut(&mut Pandoc, &mut Context) -> Result<()>;

/// The extra parts of a run for the native subcommands `build` and `watch`.
#[derive(Default)]
pub(crate) struct RunHooks<'a> {
    /// Gets the document as the writer gets it, after the filters and the
    /// native steps.
    pub capture: Option<&'a mut Option<Pandoc>>,
    /// Optional native post-processing hook run on the final document and
    /// context right before `capture` and the writer (used by `weavon build
    /// --optimize-assets`).
    pub post_process: Option<PostProcessHook<'a>>,
    /// Gets the output bytes. The run then writes no output file and
    /// nothing to standard output.
    pub output: Option<&'a mut Option<Vec<u8>>>,
    /// The host of a run without `--sandbox`. `None` gives `NativeHost`.
    pub host: Option<Box<dyn weavon::Host>>,
    /// `true` when the process ends after the run. The run then does not
    /// free the document, because the system frees the memory faster.
    pub process_exits: bool,
    /// Gets the loss report of `--loss-report` (`weavon audit`). The run
    /// then writes no report.
    pub loss_report: Option<&'a mut Option<weavon::audit::LossReport>>,
    /// Optional content-addressed persistent build cache (used by `weavon build`).
    pub persistent_cache: Option<std::sync::Arc<weavon::cache::PersistentCache>>,
    /// Optional composite SHA-256 hash of build-level dependencies (config, CSS,
    /// templates, bibliography, CSL) folded into persistent cache keys.
    pub build_dep_hash: Option<String>,
}

/// What [`convert`] collects for the caller besides the output.
#[derive(Default)]
struct Captures<'a> {
    /// Gets the document as the writer gets it.
    doc: Option<&'a mut Option<Pandoc>>,
    /// Gets the loss events of the reader and the document tree, and the
    /// names of the formats. `None` turns the loss analysis off.
    loss: Option<&'a mut LossCapture>,
}

/// The loss events that [`convert`] finds before the writer runs.
#[derive(Default)]
struct LossCapture {
    source: String,
    target: String,
    /// The writer that makes the output: the target, or for PDF output
    /// the intermediate writer of the PDF engine (`embedded` for the
    /// embedded engine).
    writer: String,
    events: Vec<weavon::audit::LossEvent>,
}

/// Runs the conversion on the thread of the caller, with the hooks.
pub(crate) fn run_with(
    settings: Settings,
    positional: Vec<String>,
    hooks: RunHooks<'_>,
) -> Result<()> {
    let RunHooks {
        capture,
        post_process,
        output,
        host,
        process_exits,
        loss_report,
        persistent_cache,
        build_dep_hash,
    } = hooks;
    let data_dir = settings
        .data_dir
        .clone()
        .unwrap_or_else(crate::default_user_data_dir);
    if settings.dump_args {
        let mut text = settings
            .output_file
            .clone()
            .unwrap_or_else(|| "-".to_owned());
        text.push('\n');
        let inputs = if positional.is_empty() {
            vec!["-".to_owned()]
        } else {
            positional
        };
        for input in inputs {
            text.push_str(&input);
            text.push('\n');
        }
        return crate::write_stdout(text.as_bytes());
    }
    let inputs = input_files(&settings, positional);

    let mut context = if settings.sandbox {
        Context::new(Box::new(SandboxHost::new(&settings, &inputs, &data_dir)))
    } else if let Some(host) = host {
        Context::new(host)
    } else {
        Context::new(Box::new(crate::native_host(&settings, &inputs)))
    };
    context.limits.max_nesting_depth = crate::CLI_MAX_NESTING_DEPTH;
    context.state.verbosity = settings.verbosity;
    context.state.trace = settings.trace;
    context.state.input_files = inputs.iter().map(|s| s.as_str().into()).collect();
    context.state.output_file = settings.output_file.as_deref().map(Into::into);
    context.state.user_data_dir = Some(data_dir.as_str().into());
    context.state.data_dirs = crate::pandoc_data_dirs()
        .into_iter()
        .map(Into::into)
        .collect();
    context.state.resource_path = settings
        .resource_path
        .iter()
        .map(|s| s.as_str().into())
        .collect();
    context.state.request_headers = settings
        .request_headers
        .iter()
        .map(|(k, v)| (k.as_str().into(), v.as_str().into()))
        .collect();
    context.state.no_check_certificate = settings.no_check_certificate;
    context.set_compat_mode(settings.native.mode);
    // `--diagnostics=json` and `sarif` write each log message in the one
    // document of `native_steps::print_diagnostics`, not as text.
    if settings.native.mode.is_native()
        && matches!(
            settings.native.diagnostics,
            Some(weavon::DiagnosticFormat::Json | weavon::DiagnosticFormat::Sarif)
        )
    {
        context.set_show_messages(false);
    }

    let can_stream_json = output.is_none();
    // `--loss-report` is a native option, so compat mode never sets it.
    let loss_format = settings
        .native
        .loss_report
        .filter(|_| settings.native.mode.is_native());
    let has_lua_script = settings
        .filters
        .iter()
        .any(|filter| matches!(filter, Filter::Lua(_)))
        || settings
            .from
            .as_deref()
            .is_some_and(|from| from.contains(".lua"))
        || settings.to.as_deref().is_some_and(|to| to.contains(".lua"));
    let needs_info_log = settings.verbosity >= Verbosity::Info
        || settings.log_file.is_some()
        || settings.trace
        || loss_format.is_some()
        || loss_report.is_some()
        || has_lua_script
        || (settings.native.mode.is_native() && settings.native.diagnostics.is_some());
    if !needs_info_log {
        context.set_record_info(false);
    }
    if loss_format.is_some()
        && loss_report.is_none()
        && let Some(report) = &settings.native.loss_report_file
    {
        check_loss_report_file(report, &settings, &inputs)?;
    }
    let mut loss = LossCapture::default();
    let captures = Captures {
        doc: capture,
        loss: loss_format.map(|_| &mut loss),
    };
    let result = convert_with_cache(
        &settings,
        &inputs,
        &data_dir,
        &mut context,
        captures,
        post_process,
        process_exits,
        can_stream_json,
        persistent_cache.as_deref(),
        build_dep_hash.as_deref(),
    );
    if result.is_ok()
        && let Some(format) = loss_format
    {
        let report = loss_report_of(loss, &context);
        match loss_report {
            Some(slot) => *slot = Some(report),
            None => emit_loss_report(&report, format, &settings.native)?,
        }
    }
    match result {
        Ok(Converted::Streamed) => Ok(()),
        Ok(converted @ (Converted::Bytes(_) | Converted::ChunkedHtml(_))) => {
            let (bytes, chunked) = match converted {
                Converted::ChunkedHtml(bytes) => (bytes, true),
                Converted::Bytes(bytes) => (bytes, false),
                Converted::Streamed => (Vec::new(), false),
            };
            // A `--fail-if-warnings` error goes into the same diagnostics.
            let finalized = finalize_log_and_warnings(&settings, &context);
            if settings.native.mode.is_native() {
                native_steps::print_diagnostics(
                    &settings.native,
                    &context,
                    finalized.as_ref().err(),
                );
            }
            finalized?;
            if let Some(slot) = output {
                *slot = Some(bytes);
                return Ok(());
            }
            let path = settings.output_file.as_deref().filter(|path| *path != "-");
            match path {
                Some(dir) if chunked && !is_zip_path(dir) => write_chunked_html_dir(dir, &bytes),
                _ => write_output(path, &bytes),
            }
        }
        Err(error) => {
            if settings.native.mode.is_native() {
                native_steps::print_diagnostics(&settings.native, &context, Some(&error));
            }
            Err(error)
        }
    }
}

/// Makes the loss report of a conversion: the events of the reader and the
/// document tree, then the events of the log and the diagnostics.
#[cold]
#[inline(never)]
fn loss_report_of(loss: LossCapture, context: &Context) -> weavon::audit::LossReport {
    let LossCapture {
        source,
        target,
        mut events,
        ..
    } = loss;
    events.extend(weavon::audit::fold_conversion_messages(
        context.log(),
        context.diagnostics(),
        context.source_map(),
    ));
    weavon::audit::LossReport::new(source, target, events)
}

/// Returns an error when the file of `--loss-report-file` is an input file
/// or the output file, because the report would overwrite that file.
#[cold]
#[inline(never)]
fn check_loss_report_file(report: &str, settings: &Settings, inputs: &[String]) -> Result<()> {
    let inputs = inputs
        .iter()
        .filter(|input| *input != "-" && !is_http_url(input))
        .map(|input| ("an input", input));
    let output = settings
        .output_file
        .iter()
        .filter(|output| *output != "-")
        .map(|output| ("the output", output));
    for (role, path) in inputs.chain(output) {
        if same_file(Path::new(report), Path::new(path)) {
            return Err(Error::Option(
                weavon_data::concat5(
                    "--loss-report-file ",
                    report,
                    " is ",
                    role,
                    " file, so the report would overwrite it. Give the report another file name.",
                )
                .into(),
            ));
        }
    }
    Ok(())
}

/// Returns `true` when two paths name the same file. The paths of a file
/// that does not exist yet are compared by the real path of the folder and
/// the file name.
fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(a), Ok(b)) = (std::fs::metadata(a), std::fs::metadata(b)) {
            return a.dev() == b.dev() && a.ino() == b.ino();
        }
    }
    real_path(a) == real_path(b)
}

fn real_path(path: &Path) -> std::path::PathBuf {
    if let Ok(real) = path.canonicalize() {
        return real;
    }
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    match (folder.canonicalize(), path.file_name()) {
        (Ok(folder), Some(name)) => folder.join(name),
        _ => std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()),
    }
}

/// Writes the loss report to the file of `--loss-report-file`, else to
/// standard error.
#[cold]
#[inline(never)]
fn emit_loss_report(
    report: &weavon::audit::LossReport,
    format: weavon::DiagnosticFormat,
    native: &crate::native::NativeSettings,
) -> Result<()> {
    match &native.loss_report_file {
        Some(path) => {
            let text = report.render(format, false, weavon::WEAVON_VERSION);
            create_parent_dirs(path)?;
            std::fs::write(path, text).map_err(|error| write_error(path, "withFile", &error))
        }
        None => {
            let text = report.render(
                format,
                std::io::stderr().is_terminal(),
                weavon::WEAVON_VERSION,
            );
            let _ = std::io::stderr().write_all(text.as_bytes());
            Ok(())
        }
    }
}

/// The output of [`convert`]: buffered bytes, or a streaming write that
/// already wrote the log, checked warnings, printed diagnostics, and flushed
/// the output sink.
enum Converted {
    Bytes(Vec<u8>),
    /// The ZIP archive of `chunkedhtml`. As in Pandoc, an output path
    /// without the `.zip` extension gets a folder with the files.
    ChunkedHtml(Vec<u8>),
    Streamed,
}

#[cfg(test)]
impl Converted {
    fn into_bytes(self) -> Vec<u8> {
        match self {
            Converted::Bytes(bytes) | Converted::ChunkedHtml(bytes) => bytes,
            Converted::Streamed => Vec::new(),
        }
    }
}

/// Pandoc writes the log after the conversion (so it reads its inputs first)
/// and before the output; a failure for warnings writes no output. In
/// native mode, a structured warning or error, for example
/// `W_PDF_GLYPH_MISSING`, also fails `--fail-if-warnings`.
fn finalize_log_and_warnings(settings: &Settings, context: &Context) -> Result<()> {
    if let Some(path) = &settings.log_file {
        write_log(path, context.log())?;
    }
    let logged_warning = context
        .log()
        .iter()
        .any(|message| message.level() <= Verbosity::Warning);
    let structured_warning = settings.native.mode.is_native()
        && context.diagnostics().iter().any(|diagnostic| {
            matches!(
                diagnostic.severity,
                weavon::Severity::Warning | weavon::Severity::Error
            )
        });
    if settings.fail_if_warnings && (logged_warning || structured_warning) {
        return Err(Error::FailOnWarning);
    }
    Ok(())
}

/// Creates missing parent directories of `path` matching Haskell's
/// `createDirectoryIfMissing True` on the normalized parent path (I-CLI-29).
fn create_parent_dirs(path: &str) -> Result<()> {
    let Some(parent) = Path::new(path).parent() else {
        return Ok(());
    };
    let raw = parent.to_string_lossy();
    if raw.is_empty() {
        return Ok(());
    }
    let normalized = crate::defaults::collapse_separators(&raw);
    if normalized.is_empty() || normalized == "." || normalized == "/" {
        return Ok(());
    }
    create_dir_if_missing(&normalized)
}

fn create_dir_if_missing(dir: &str) -> Result<()> {
    if Path::new(dir).is_dir() {
        return Ok(());
    }
    match std::fs::create_dir(dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if let Some(parent) = Path::new(dir).parent() {
                let parent_str = parent.to_string_lossy();
                if !parent_str.is_empty() && parent_str != dir {
                    create_dir_if_missing(&parent_str)?;
                    return std::fs::create_dir(dir).or_else(|retry_error| {
                        if Path::new(dir).is_dir() {
                            Ok(())
                        } else {
                            Err(io_error(dir, "createDirectory", &retry_error))
                        }
                    });
                }
            }
            Err(io_error(dir, "createDirectory", &error))
        }
        Err(_) if Path::new(dir).is_dir() => Ok(()),
        Err(error) => Err(io_error(dir, "createDirectory", &error)),
    }
}

/// Writes the output to a file or to standard output.
fn write_output(output: Option<&str>, bytes: &[u8]) -> Result<()> {
    match output {
        // The output file is written also in sandbox mode, so it bypasses the host.
        Some(path) => {
            create_parent_dirs(path)?;
            std::fs::write(path, bytes).map_err(|error| write_error(path, "withFile", &error))
        }
        None => crate::write_stdout(bytes),
    }
}

/// Returns `true` when `path` has the extension `.zip` (any case).
fn is_zip_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
}

/// Writes the files of the `chunkedhtml` archive `zip` into the new folder
/// `dir`, as Pandoc does. An existing `dir` is an error, so no file is
/// replaced. An entry with an absolute path or a `..` part is an error.
#[cold]
#[inline(never)]
fn write_chunked_html_dir(dir: &str, zip: &[u8]) -> Result<()> {
    use weavon_archive::zip::{Archive, ArchiveLimits};
    create_parent_dirs(dir)?;
    std::fs::create_dir(dir).map_err(|error| io_error(dir, "createDirectory", &error))?;
    let archive_error = |error: weavon_archive::zip::ArchiveError| {
        Error::Io(weavon_data::concat3(dir, ": ", &error.to_string()).into())
    };
    let mut archive = Archive::open(zip, ArchiveLimits::default()).map_err(archive_error)?;
    let names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    for name in names {
        if name.ends_with('/') {
            continue;
        }
        let safe = !name.is_empty()
            && !name.starts_with('/')
            && !name.contains(['\\', ':'])
            && name.split('/').all(|part| !matches!(part, "" | "." | ".."));
        if !safe {
            return Err(Error::Io(
                weavon_data::concat3(dir, ": unsafe path in the chunkedhtml archive: ", &name)
                    .into(),
            ));
        }
        let path = Path::new(dir).join(&name);
        let shown = path.to_string_lossy().into_owned();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| io_error(&parent.to_string_lossy(), "createDirectory", &error))?;
        }
        let contents = archive
            .read(&name)
            .map_err(archive_error)?
            .unwrap_or_default();
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut file| file.write_all(&contents))
            .map_err(|error| write_error(&shown, "withFile", &error))?;
    }
    Ok(())
}

/// Streams Pandoc JSON directly into a 64 KiB buffered writer without
/// materializing the full JSON string while the `Pandoc` AST is still live.
fn stream_json_output(
    doc: &Pandoc,
    output: Option<&str>,
    standalone: bool,
    eol: Eol,
) -> Result<()> {
    const STREAM_BUF_BYTES: usize = 64 << 10;
    let trailer: &[u8] = if standalone {
        b""
    } else if eol.is_crlf() {
        b"\r\n"
    } else {
        b"\n"
    };
    match output {
        Some(path) => {
            create_parent_dirs(path)?;
            let file = std::fs::File::create(path)
                .map_err(|error| write_error(path, "withFile", &error))?;
            let mut writer = BufWriter::with_capacity(STREAM_BUF_BYTES, file);
            weavon::ast::json::to_json_writer(doc, &mut writer)
                .and_then(|()| writer.write_all(trailer))
                .and_then(|()| writer.flush())
                .map_err(|error| write_error(path, "withFile", &error))
        }
        None => {
            let stdout = std::io::stdout();
            let mut writer = BufWriter::with_capacity(STREAM_BUF_BYTES, stdout.lock());
            match weavon::ast::json::to_json_writer(doc, &mut writer)
                .and_then(|()| writer.write_all(trailer))
                .and_then(|()| writer.flush())
            {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
                Err(error) => Err(Error::Io(format!("<stdout>: {error}").into())),
            }
        }
    }
}

/// The writer of a conversion: a built-in writer, or a custom writer
/// script with its kind and the extension names that it sees.
enum OutputWriter {
    Builtin(weavon::Writer),
    Script(crate::lua::CustomScript, ScriptKind, Vec<weavon::ast::Text>),
}

impl OutputWriter {
    /// `true` when the writer uses the template text. A custom writer gets
    /// the template in its options.
    fn renders_template(&self) -> bool {
        match self {
            OutputWriter::Builtin(writer) => writer.renders_template(),
            OutputWriter::Script(..) => true,
        }
    }

    fn write(
        &mut self,
        doc: &Pandoc,
        options: &WriterOptions,
        context: &mut Context,
    ) -> Result<Output> {
        match self {
            OutputWriter::Builtin(writer) => writer.write(doc, options, context),
            OutputWriter::Script(script, kind, names) => {
                script.write(*kind, doc, options, names, context)
            }
        }
    }
}

/// Paths and byte digests read from the host during a tracked reader invocation.
pub(crate) struct RecordedReads {
    pub(crate) paths: Vec<String>,
    pub(crate) read_digests: std::collections::BTreeMap<String, weavon::ReadDigest>,
    pub(crate) untrackable: bool,
}

/// Builds dependency digests purely from the bytes actually returned by the
/// host during conversion, avoiding a second disk read on cache miss and
/// refusing to cache whenever any dependency was unread, failed, oversized,
/// untrackable, or disagreed across two reads.
pub(crate) fn finalize_recorded_deps(
    recorded: &RecordedReads,
    included_files: &[String],
) -> Option<Vec<weavon::cache::DepDigest>> {
    if recorded.untrackable {
        return None;
    }
    let mut dep_paths: Vec<String> =
        Vec::with_capacity(recorded.paths.len() + included_files.len());
    dep_paths.extend(recorded.paths.iter().cloned());
    dep_paths.extend(included_files.iter().cloned());
    dep_paths.sort_cold();
    dep_paths.dedup();
    let mut deps = Vec::with_capacity(dep_paths.len());
    for dep_path in dep_paths {
        match recorded.read_digests.get(&dep_path) {
            Some(weavon::ReadDigest::Consistent { sha256, bytes }) => {
                let digest =
                    weavon::cache::DepDigest::from_recorded(dep_path, sha256.clone(), *bytes)?;
                deps.push(digest);
            }
            Some(weavon::ReadDigest::Inconsistent) | None => return None,
        }
    }
    Some(deps)
}

struct SlotHost {
    inner: Box<dyn weavon::Host>,
    return_slot: std::sync::Arc<std::sync::Mutex<Option<Box<dyn weavon::Host>>>>,
    untrackable: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for SlotHost {
    fn drop(&mut self) {
        let original = std::mem::replace(&mut self.inner, Box::new(weavon::PureHost::default()));
        *self
            .return_slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(original);
    }
}

impl weavon::Host for SlotHost {
    fn is_sandboxed(&self) -> bool {
        self.inner.is_sandboxed()
    }

    fn read_file(&mut self, path: &str) -> std::io::Result<Vec<u8>> {
        self.inner.read_file(path)
    }

    fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> std::io::Result<Vec<u8>> {
        self.inner.read_file_limited(path, max_bytes)
    }

    fn read_font(&mut self, path: &str, max_bytes: usize) -> std::io::Result<Vec<u8>> {
        self.inner.read_font(path, max_bytes)
    }

    fn read_regular_file(
        &mut self,
        path: &str,
        max_bytes: Option<usize>,
    ) -> std::io::Result<Vec<u8>> {
        self.inner.read_regular_file(path, max_bytes)
    }

    fn file_exists(&mut self, path: &str) -> bool {
        self.inner.file_exists(path)
    }

    fn write_file(&mut self, path: &str, contents: &[u8]) -> std::io::Result<()> {
        self.inner.write_file(path, contents)
    }

    fn write_media_file(
        &mut self,
        root_dir: &str,
        rel_path: &str,
        contents: &[u8],
    ) -> std::io::Result<()> {
        self.inner.write_media_file(root_dir, rel_path, contents)
    }

    fn fetch_url(
        &mut self,
        url: &str,
        headers: &[(weavon::ast::Text, weavon::ast::Text)],
    ) -> Result<(Vec<u8>, Option<weavon::ast::Text>)> {
        self.untrackable
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.inner.fetch_url(url, headers)
    }

    fn supports_single_hop_fetch(&self) -> bool {
        self.inner.supports_single_hop_fetch()
    }

    fn fetch(&mut self, request: &weavon::FetchRequest<'_>) -> Result<weavon::FetchResponse> {
        self.untrackable
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.inner.fetch(request)
    }

    fn current_time(&mut self) -> weavon::Timestamp {
        self.untrackable
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.inner.current_time()
    }

    fn random_bytes(&mut self, count: usize) -> Vec<u8> {
        self.untrackable
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.inner.random_bytes(count)
    }

    fn environment_variable(&mut self, name: &str) -> Option<weavon::ast::Text> {
        self.untrackable
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.inner.environment_variable(name)
    }

    fn show_log_message(&mut self, message: &LogMessage) {
        self.inner.show_log_message(message);
    }

    fn list_directory(&mut self, path: &str) -> std::io::Result<Vec<weavon::ast::Text>> {
        self.untrackable
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.inner.list_directory(path)
    }

    fn create_directory(&mut self, path: &str, parents: bool) -> std::io::Result<()> {
        self.inner.create_directory(path, parents)
    }

    fn remove_file(&mut self, path: &str) -> std::io::Result<()> {
        self.inner.remove_file(path)
    }

    fn remove_directory(&mut self, path: &str, recursive: bool) -> std::io::Result<()> {
        self.inner.remove_directory(path, recursive)
    }

    fn rename(&mut self, from: &str, to: &str) -> std::io::Result<()> {
        self.inner.rename(from, to)
    }

    fn copy_file(&mut self, from: &str, to: &str) -> std::io::Result<()> {
        self.inner.copy_file(from, to)
    }

    fn path_kind(&mut self, path: &str, follow_links: bool) -> std::io::Result<weavon::PathKind> {
        self.inner.path_kind(path, follow_links)
    }

    fn is_regular_file(&mut self, path: &str) -> std::io::Result<bool> {
        self.inner.is_regular_file(path)
    }

    fn path_times(&mut self, path: &str) -> std::io::Result<weavon::PathTimes> {
        self.inner.path_times(path)
    }

    fn canonical_path(&mut self, path: &str) -> std::io::Result<weavon::ast::Text> {
        self.inner.canonical_path(path)
    }

    fn working_directory(&mut self) -> std::io::Result<weavon::ast::Text> {
        self.inner.working_directory()
    }

    fn set_working_directory(&mut self, path: &str) -> std::io::Result<()> {
        self.inner.set_working_directory(path)
    }

    fn environment(&mut self) -> std::io::Result<Vec<(weavon::ast::Text, weavon::ast::Text)>> {
        self.inner.environment()
    }

    fn set_environment_variable(&mut self, name: &str, value: Option<&str>) -> std::io::Result<()> {
        self.inner.set_environment_variable(name, value)
    }

    fn run_process(
        &mut self,
        program: &str,
        arguments: &[weavon::ast::Text],
        input: &[u8],
    ) -> std::io::Result<weavon::ProcessOutput> {
        self.untrackable
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.inner.run_process(program, arguments, input)
    }

    fn run_process_with(
        &mut self,
        request: &weavon::ProcessRequest<'_>,
    ) -> std::io::Result<weavon::ProcessOutput> {
        self.untrackable
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.inner.run_process_with(request)
    }

    fn run_process_until(
        &mut self,
        request: &weavon::ProcessRequest<'_>,
        deadline: Option<std::time::Instant>,
        cancel: Option<&weavon::CancelToken>,
    ) -> std::io::Result<weavon::ProcessOutput> {
        self.untrackable
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.inner.run_process_until(request, deadline, cancel)
    }

    fn create_temporary_directory(
        &mut self,
        parent: &str,
        template: &str,
    ) -> std::io::Result<weavon::ast::Text> {
        self.inner.create_temporary_directory(parent, template)
    }

    fn processor_time(&mut self) -> std::io::Result<std::time::Duration> {
        self.inner.processor_time()
    }
}

/// Temporarily wraps `context`'s host in a [`weavon::RecordingHost`] to record
/// all reader-level filesystem dependencies (such as AsciiDoc `include::`,
/// LaTeX `\input`, RST `.. include::`, and Org `#+INCLUDE:`), restoring the
/// original host before returning.
pub(crate) fn record_host_reads<T>(
    context: &mut Context,
    f: impl FnOnce(&mut Context) -> T,
) -> (T, RecordedReads) {
    let return_slot = std::sync::Arc::new(std::sync::Mutex::new(None));
    let untrackable = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let original = context.replace_host(Box::new(weavon::PureHost::default()));
    let slot_host = SlotHost {
        inner: original,
        return_slot: std::sync::Arc::clone(&return_slot),
        untrackable: std::sync::Arc::clone(&untrackable),
    };
    let (recording, dep_log) = weavon::RecordingHost::new(slot_host);
    let _ = context.replace_host(Box::new(recording));

    struct RestoreGuard<'a> {
        context: &'a mut Context,
        return_slot: std::sync::Arc<std::sync::Mutex<Option<Box<dyn weavon::Host>>>>,
    }
    impl Drop for RestoreGuard<'_> {
        fn drop(&mut self) {
            let wrapper = self
                .context
                .replace_host(Box::new(weavon::PureHost::default()));
            drop(wrapper);
            if let Some(original) = self
                .return_slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
            {
                let _ = self.context.replace_host(original);
            }
        }
    }

    let guard = RestoreGuard {
        context,
        return_slot,
    };
    let out = f(guard.context);
    drop(guard);
    (
        out,
        RecordedReads {
            paths: dep_log.paths(),
            read_digests: dep_log.read_digests(),
            untrackable: untrackable.load(std::sync::atomic::Ordering::Relaxed),
        },
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "AST cache key folds format, reader options, metadata layers, settings, inputs, and build deps"
)]
fn ast_cache_key(
    from_name: &str,
    reader_options: &ReaderOptions,
    settings: &Settings,
    data_dir: &str,
    apply_east_asian: bool,
    file_meta_json: &str,
    cli_meta_json: &str,
    raw: &[RawInput],
    build_dep_hash: Option<&str>,
) -> String {
    let mut exts = String::new();
    for ext in reader_options.extensions.iter() {
        if !exts.is_empty() {
            exts.push(',');
        }
        exts.push_str(ext.name());
    }
    let track_changes = match reader_options.track_changes {
        weavon::TrackChanges::AcceptChanges => "accept",
        weavon::TrackChanges::RejectChanges => "reject",
        weavon::TrackChanges::AllChanges => "all",
    };
    let ipynb_output = match reader_options.ipynb_output {
        weavon::IpynbOutput::Best => "best",
        weavon::IpynbOutput::All => "all",
        weavon::IpynbOutput::None => "none",
    };
    let mut builder = weavon::cache::CacheKeyBuilder::new("ast")
        .field_str("from", from_name)
        .field_str("data_dir", data_dir)
        .field_str("extensions", &exts)
        .field_bool("standalone", reader_options.standalone)
        .field("columns", &reader_options.columns.to_le_bytes())
        .field("tab_stop", &reader_options.tab_stop.to_le_bytes())
        .field_bool("preserve_tabs", settings.preserve_tabs)
        .field_bool("file_scope", settings.file_scope)
        .field_bool("strip_comments", reader_options.strip_comments)
        .field_bool("native_features", reader_options.native_features)
        .field_bool("preserve_yaml_types", reader_options.preserve_yaml_types)
        .field_bool("main_content", settings.native.main_content)
        .field_bool("apply_east_asian", apply_east_asian)
        .field_str("track_changes", track_changes)
        .field_str("ipynb_output", ipynb_output)
        .field_str(
            "default_image_extension",
            &reader_options.default_image_extension,
        )
        .field_str(
            "output_format",
            reader_options.output_format.as_deref().unwrap_or(""),
        )
        .field_str(
            "reader_language",
            reader_language(settings).as_deref().unwrap_or(""),
        )
        .field_str(
            "include_root",
            settings.native.include_root.as_deref().unwrap_or(""),
        )
        .field_bool(
            "allow_include_outside",
            settings.native.allow_include_outside,
        )
        .field_str("file_meta_json", file_meta_json)
        .field_str("cli_meta_json", cli_meta_json)
        .field_u64(
            "indented_code_classes_len",
            reader_options.indented_code_classes.len() as u64,
        );
    for cls in &reader_options.indented_code_classes {
        builder = builder.field_str("indented_code_class", cls);
    }
    builder = builder.field_u64("typst_inputs_len", reader_options.typst_inputs.len() as u64);
    for (k, v) in &reader_options.typst_inputs {
        builder = builder
            .field_str("typst_input_key", k)
            .field_str("typst_input_val", v);
    }
    builder = builder.field_u64("resource_path_len", settings.resource_path.len() as u64);
    for dir in &settings.resource_path {
        builder = builder.field_str("resource_path", dir);
    }
    for abbr in reader_options.abbreviations.iter() {
        builder = builder.field_str("abbreviations", abbr);
    }
    if let Some(dep_hash) = build_dep_hash {
        builder = builder.field_str("build_deps", dep_hash);
    }
    for item in raw {
        builder = builder
            .field_str("input_name", &item.name)
            .field("input_bytes", &item.bytes);
    }
    builder.finish()
}

#[cfg(test)]
#[expect(
    clippy::too_many_arguments,
    reason = "internal conversion runner accepts settings, hooks, and streaming flag"
)]
fn convert(
    settings: &Settings,
    inputs: &[String],
    data_dir: &str,
    context: &mut Context,
    captures: Captures<'_>,
    post_process: Option<PostProcessHook<'_>>,
    process_exits: bool,
    can_stream_json: bool,
) -> Result<Converted> {
    convert_with_cache(
        settings,
        inputs,
        data_dir,
        context,
        captures,
        post_process,
        process_exits,
        can_stream_json,
        None,
        None,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "conversion pipeline receives settings, inputs, context, capture hooks, and optional build cache"
)]
fn convert_with_cache(
    settings: &Settings,
    inputs: &[String],
    data_dir: &str,
    context: &mut Context,
    captures: Captures<'_>,
    post_process: Option<PostProcessHook<'_>>,
    process_exits: bool,
    can_stream_json: bool,
    persistent_cache: Option<&weavon::cache::PersistentCache>,
    build_dep_hash: Option<&str>,
) -> Result<Converted> {
    let Captures { doc: capture, loss } = captures;
    let mut loss = loss;
    let output = settings.output_file.as_deref().filter(|path| *path != "-");
    let pdf_output = settings.to.as_deref() == Some("pdf")
        || output.and_then(format_from_extension) == Some("pdf");
    let standalone = settings.is_standalone() || pdf_output;
    let mode = settings.native.mode;
    // Standalone `--pdf-check`: when the caller passes a PDF input without `-o` or `-t`,
    // validate that PDF directly instead of converting it to HTML.
    if mode.is_native()
        && let Some(standard) = settings.native.pdf_check
        && settings.output_file.is_none()
        && settings.to.is_none()
        && inputs.len() == 1
        && inputs[0] != "-"
        && inputs[0].to_ascii_lowercase().ends_with(".pdf")
    {
        return run_standalone_pdf_check(&inputs[0], standard, settings, context);
    }
    if mode.is_native() && settings.native.pdf_check.is_some() && !pdf_output {
        return Err(Error::Option(
            "--pdf-check requires either PDF output (-o FILE.pdf or -t pdf) or a single .pdf input file."
                .into(),
        ));
    }
    let default_embedded_pdf = pdf_output
        && mode.is_native()
        && settings.pdf_engine.is_none()
        && matches!(settings.to.as_deref(), None | Some("pdf"));
    let embedded_pdf_selected = default_embedded_pdf
        || (pdf_output
            && mode.is_native()
            && settings.pdf_engine.as_deref() == Some(weavon_pdf::EMBEDDED_ENGINE));
    if mode.is_native() && has_pdf_assembly_options(&settings.native) && !embedded_pdf_selected {
        return Err(pdf_assembly_requires_embedded_err(true));
    }
    // Native mode clips a single http(s) URL with no `-f`, and reads standard
    // input with no `-f` first to sniff the format from its bytes (ADR 34 item 6).
    let mut clipped_page = None;
    let mut stdin_bytes = None;
    let from = match &settings.from {
        Some(from) => from.clone(),
        None if mode.is_native()
            && !settings.sandbox
            && inputs.len() == 1
            && clipper::is_http_url(&inputs[0]) =>
        {
            let page = clipper::fetch_page(&inputs[0], context)?;
            let format = page.format.clone();
            clipped_page = Some(page);
            format
        }
        None if mode.is_native() && (inputs.is_empty() || inputs == ["-"]) => {
            let bytes = input::read_stdin_limited(context.limits.max_input_size)?;
            let format = weavon::sniff_format(&bytes).format.to_owned();
            stdin_bytes = Some(bytes);
            format
        }
        None if mode.is_native()
            && inputs
                .iter()
                .all(|path| format_from_extension(path).is_none()) =>
        {
            let limit = usize::try_from(context.limits.max_input_size).unwrap_or(usize::MAX);
            let sniffed = inputs
                .iter()
                .find(|path| *path != "-" && !clipper::is_http_url(path))
                .filter(|path| std::fs::metadata(path).is_ok_and(|meta| meta.is_file()))
                .and_then(|path| context.host().read_regular_file(path, Some(limit)).ok())
                .map(|bytes| weavon::sniff_format(&bytes).format.to_owned());
            sniffed.unwrap_or_else(|| guess_format(inputs, "markdown", context))
        }
        None => guess_format(inputs, "markdown", context),
    };
    if context.state.source_url.is_none()
        && let Some(first_url) = inputs.first().filter(|p| clipper::is_http_url(p))
    {
        context.state.source_url = Some(first_url.as_str().into());
    }
    let to = settings
        .to
        .clone()
        .unwrap_or_else(|| guess_output_format(output, &mut *context));
    let from_spec = input::format_spec_with_mode(&from, mode)?;
    // Pandoc loads a custom reader script before it checks the extensions.
    // The script gets the options of each read when it reads.
    let (mut reader, reader_extensions) =
        InputReader::select(&from_spec, settings, data_dir, context)?;
    let mut reader_options = reader_options(settings, reader_extensions, standalone);
    // The program applies `east_asian_line_breaks` after the reader; the
    // readers of Pandoc do not look at it.
    let east_asian_line_breaks = reader_options
        .extensions
        .contains(Extension::EastAsianLineBreaks);
    reader_options
        .extensions
        .disable(Extension::EastAsianLineBreaks);
    let to_spec = input::format_spec_with_mode(&to, mode)?;
    // The embedded engine writes the PDF from the document tree in this
    // process, so it needs no program and works in the sandbox. In native
    // mode, PDF output defaults to `embedded` when no `--pdf-engine` and no
    // intermediate `-t` format are requested; compat mode keeps `pdflatex`.
    let embedded_pdf = embedded_pdf_selected;
    let (to_spec, pdf_plan) = if embedded_pdf {
        if let Some(writer) = settings.to.as_deref().filter(|to| *to != "pdf") {
            let base = format_spec(writer)?.name;
            return Err(Error::App(
                weavon_data::concat4(
                    "pdf-engine ",
                    weavon_pdf::EMBEDDED_ENGINE,
                    " is not compatible with output format ",
                    &base,
                )
                .into(),
            ));
        }
        (format_spec("latex")?, None)
    } else if pdf_output {
        if mode.is_native() && has_pdf_assembly_options(&settings.native) {
            return Err(pdf_assembly_requires_embedded_err(false));
        }
        let plan =
            weavon_pdf::resolve_pdf_plan(settings.to.as_deref(), settings.pdf_engine.as_deref())?;
        (format_spec(plan.writer())?, Some(plan))
    } else {
        (to_spec, None)
    };
    reader_options.output_format = Some(to_spec.name.clone());
    // Pandoc calls the `Template` function of a custom writer after it
    // loads the script, before the extension check; it compiles the text
    // only when it uses it.
    let mut script_template = None;
    let citeproc_enabled = settings.filters.contains(&Filter::Citeproc);
    let (writer, writer_extensions) = if crate::lua::is_script(&to_spec.name) {
        let defaults = (ReaderOptions::default(), WriterOptions::default());
        let script_options = crate::lua::Options {
            reader: &defaults.0,
            writer: &defaults.1,
        };
        let mut script =
            crate::lua::load_custom(&to_spec.name, settings, data_dir, script_options, context)?;
        let kind = script.writer_kind()?;
        script_template = script.template(context)?;
        let (mut names, known) = script.extensions(&to_spec)?;
        if citeproc_enabled {
            names.retain(|name| name != "citations");
        }
        (OutputWriter::Script(script, kind, names), known)
    } else {
        let writer = formats::writer_with_mode(&to_spec.name, mode)
            .ok_or(Error::UnknownWriter(to_spec.name.clone()))?;
        let replacement = match to_spec.name.as_str() {
            "asciidoctor" => Some("use asciidoc instead"),
            "markdown_github" => Some("Use gfm instead."),
            _ => None,
        };
        if let Some(message) = replacement {
            context.report(LogMessage::Deprecated(to_spec.name.clone(), message.into()));
        }
        (
            OutputWriter::Builtin(writer),
            to_spec.extensions_with_mode(mode)?,
        )
    };
    let mut writer_extensions = writer_extensions;
    // Pandoc disables citations for the writer even with an explicit +citations.
    if citeproc_enabled {
        writer_extensions.disable(Extension::Citations);
    }
    let mut writer_options = writer_options(settings, writer_extensions);
    if settings.output_file.is_none()
        && !pdf_output
        && is_binary_format(&to_spec.name)
        && std::io::stdout().is_terminal()
    {
        return Err(terminal_output_error(&to_spec.name));
    }
    writer_options.epub_metadata = settings
        .epub_metadata
        .as_deref()
        .map(|path| read_epub_metadata(path, context).map(Into::into))
        .transpose()?;
    let files = TemplateFiles::new(settings, data_dir);
    let mut writer = writer;
    let compiled_template = match (&settings.template, &writer) {
        (Some(name), _) => Some(find_template(name, &to_spec.name, &files, context)?),
        // A custom writer gives its template in the global `Template`.
        (None, OutputWriter::Script(..)) if standalone => {
            let Some(text) = script_template else {
                return Err(Error::NoTemplate(to_spec.name.clone()));
            };
            let text = TemplateText {
                path: to_spec.name.to_string(),
                text,
                is_file: true,
            };
            Some(crate::template::compile_with_refs(&text, &files, context)?)
        }
        (None, _) if standalone => {
            let mut text = crate::template::default_template(&to_spec.name, &files, context)?;
            if mode.is_native()
                && !text.is_file
                && matches!(to_spec.name.as_str(), "html" | "html5" | "html4")
            {
                text.text = text.text.replacen(
                    "<meta name=\"generator\" content=\"pandoc $pandoc-version$\" />",
                    &weavon_data::concat3(
                        "<meta name=\"generator\" content=\"weavon ",
                        weavon::WEAVON_VERSION,
                        "\" />",
                    ),
                    1,
                );
            }
            Some(crate::template::compile_with_refs(&text, &files, context)?)
        }
        (None, _) => None,
    };
    let (template, template_refs) = match compiled_template {
        Some((template, refs)) => (Some(template), refs),
        None => (None, crate::template::TemplateRefs::default()),
    };
    let syntax_definitions = read_syntax_definitions(settings, context)?;
    // Pandoc reads the template, then the theme file, then the include files.
    let style = settings.syntax_highlighting.as_str();
    let highlight_theme = if !matches!(style, "none" | "default" | "idiomatic") {
        load_highlight_theme(style, |path| {
            context
                .host()
                .read_file_limited(path, weavon_highlight::MAX_THEME_BYTES)
        })?
    } else {
        None
    };
    if standalone
        && !writer.renders_template()
        && weavon_data::default_template(&to_spec.name).is_some()
    {
        return Err(subsystem::missing(Subsystem::Templates));
    }
    // Pandoc reads the before-body files, then the after-body files, then the header files.
    let mut includes = Includes::default();
    for (paths, texts) in [
        (&settings.include_before_body, &mut includes.before),
        (&settings.include_after_body, &mut includes.after),
        (&settings.include_in_header, &mut includes.header),
    ] {
        for path in paths {
            let bytes = read_include(path, settings, context)?;
            check_utf8(path, &bytes)?;
            // Pandoc cleans an include file as a template.
            texts.push(String::from_utf8_lossy(&clean_template(bytes)).into_owned());
        }
    }
    reader_options.abbreviations = abbreviations(settings, data_dir, context)?;
    let mut file_metadata = Some(if settings.metadata_files.is_empty() {
        weavon::ast::Meta::default()
    } else {
        read_metadata_files(
            settings,
            data_dir,
            &metadata_options(&reader_options, &from_spec.name),
            context,
        )?
    });

    if pdf_output && settings.output_file.is_none() && std::io::stdout().is_terminal() {
        return Err(terminal_output_error("pdf"));
    }
    let preserve_office_shadow = mode.is_native()
        && matches!(
            (from_spec.name.as_str(), to_spec.name.as_str()),
            ("docx", "docx") | ("pptx", "pptx")
        );
    context.set_preserve_office_shadow(preserve_office_shadow);
    if mode.is_native()
        && let Some(fallback) = &settings.native.pdf_fallback
    {
        context.set_trusted_pdf_fallback(Some(fallback.as_str().into()));
    }
    if let Some(loss) = loss.as_deref_mut() {
        // The readers record the source span of each node, so that each
        // loss event has the exact range of its node.
        context.set_track_source_spans(true);
        loss.source = from_spec.name.to_string();
        loss.target = if pdf_output {
            "pdf".to_owned()
        } else {
            to_spec.name.to_string()
        };
        // For PDF output, `to_spec` is the intermediate writer of the engine.
        loss.writer = if embedded_pdf {
            "embedded".to_owned()
        } else {
            to_spec.name.to_string()
        };
    }
    let mut office_events = Vec::new();
    let apply_east_asian = east_asian_line_breaks
        && !(writer_options
            .extensions
            .contains(Extension::EastAsianLineBreaks)
            && settings.wrap == WrapOption::WrapPreserve);
    let active_cache =
        persistent_cache.filter(|_| !settings.sandbox && mode.is_native() && loss.is_none());
    let mut already_expanded_include = false;
    let mut already_applied_metadata = false;
    let mut include_deps: Vec<weavon::cache::DepDigest> = Vec::new();
    let mut doc = if let Some(page) = clipped_page {
        read_sandbox_named_files(settings, context)?;
        load_translations(
            reader_language(settings).as_deref(),
            Phase::Reader,
            data_dir,
            context,
        );
        let mut parsed = if page.is_html {
            clipper::clip_html_article(page, settings, &reader_options, context)?
        } else {
            let raw = vec![RawInput {
                name: page.final_url,
                bytes: page.bytes,
                content_type: page.content_type,
            }];
            reader.read(&from_spec.name, settings, raw, &reader_options, context)?
        };
        if apply_east_asian {
            remove_east_asian_line_breaks(&mut parsed);
        }
        parsed
    } else if let Some(pc) = active_cache.filter(|_| {
        stdin_bytes.is_none()
            && reader.is_builtin()
            && !inputs.iter().any(|p| clipper::is_http_url(p))
    }) {
        read_cached_document(
            pc,
            inputs,
            &from_spec.name,
            settings,
            data_dir,
            &mut reader,
            &reader_options,
            apply_east_asian,
            &mut file_metadata,
            build_dep_hash,
            &mut already_expanded_include,
            &mut already_applied_metadata,
            &mut include_deps,
            context,
        )?
    } else {
        let raw = read_inputs(inputs, stdin_bytes, context)?;
        if loss.is_some() {
            for item in &raw {
                office_events.extend(weavon::audit::scan_office_package(
                    &item.bytes,
                    &from_spec.name,
                    &reader_options,
                    context,
                )?);
            }
        }
        read_sandbox_named_files(settings, context)?;
        load_translations(
            reader_language(settings).as_deref(),
            Phase::Reader,
            data_dir,
            context,
        );
        if can_passthrough_json(
            settings,
            &from_spec.name,
            &to_spec.name,
            &reader,
            &writer,
            &reader_options,
            &raw,
            standalone,
            apply_east_asian,
            &capture,
            &loss,
            &post_process,
        ) {
            let max_depth = context.limits.max_nesting_depth.saturating_mul(2);
            let input_bytes = &raw[0].bytes;
            let body = input_bytes.strip_suffix(b"\n").unwrap_or(input_bytes);
            if weavon::ast::json::is_canonical_pandoc_json(body, max_depth) {
                if can_stream_json {
                    finalize_log_and_warnings(settings, context)?;
                }
                let mut bytes = match raw.into_iter().next() {
                    Some(item) => item.bytes,
                    None => Vec::new(),
                };
                if !bytes.ends_with(b"\n") {
                    bytes.push(b'\n');
                }
                if can_stream_json {
                    write_output(output, &bytes)?;
                    if mode.is_native() {
                        native_steps::print_diagnostics(&settings.native, context, None);
                    }
                    if process_exits {
                        std::mem::forget(bytes);
                    }
                    return Ok(Converted::Streamed);
                }
                return Ok(Converted::Bytes(bytes));
            }
        }
        // The reader takes the input bytes, so they are freed before the writer runs.
        let mut parsed = reader.read(&from_spec.name, settings, raw, &reader_options, context)?;
        if apply_east_asian {
            remove_east_asian_line_breaks(&mut parsed);
        }
        parsed
    };
    // A native DOCX to DOCX or PPTX to PPTX run of one file keeps the source
    // package when the reader saved it. The state of the document after the
    // read tells later whether the writer can replay the package.
    let read_state =
        (loss.is_some() && inputs.len() <= 1 && context.office_shadow.is_some()).then(|| {
            (
                weavon::OfficeShadow::hash_blocks(&doc.blocks),
                doc.meta.clone(),
            )
        });

    if !already_applied_metadata {
        apply_metadata(&mut doc, file_metadata.take().unwrap_or_default(), settings);
        add_citation_metadata(&mut doc, settings);
    }
    // Transclusion, diagrams, cross-references and the citation lockfile
    // run before the filters, so they come before `--citeproc` (ADR 34
    // items 9, 10 and 11).
    if mode.is_native() {
        if !already_applied_metadata {
            native_steps::apply_native_metadata(&mut doc, &settings.native);
        }
        native_steps::expand(
            &mut doc,
            inputs,
            &reader_options,
            &to_spec.name,
            settings,
            already_expanded_include,
            active_cache,
            build_dep_hash,
            &include_deps,
            context,
        )?;
    }
    // A filter gets the reader options as the reader of Pandoc has them.
    if east_asian_line_breaks {
        reader_options
            .extensions
            .enable(Extension::EastAsianLineBreaks);
    }
    // Pandoc gives a format without default extensions (`json`, `native`,
    // `docbook`) and `gfm` (I-CLI-54) the extension `auto_identifiers` in
    // Lua-visible reader options. The filters see it; the reader has run.
    if weavon::default_extensions(&from_spec.name).is_empty() || from_spec.name == "gfm" {
        reader_options.extensions.enable(Extension::AutoIdentifiers);
    }
    // A Lua filter sees the writer options, so they are ready before the filters.
    writer_options.syntax_definitions = syntax_definitions;
    writer_options.highlight_theme = highlight_theme;
    // Pandoc ignores the template text of a format without a default
    // template; its writer takes the presence of a template as the
    // standalone flag.
    writer_options.template = template.map(|template| {
        if writer.renders_template() {
            template
        } else {
            Default::default()
        }
    });
    let has_lua_filter = settings
        .filters
        .iter()
        .any(|filter| matches!(filter, Filter::Lua(_)));
    let has_native_writer_vars = mode.is_native()
        && (settings.native.docx_live_fields
            || settings.native.pdf_preset.is_some()
            || settings.native.pdf_standard.is_some()
            || settings.native.pdf_fallback.is_some()
            || settings.native.pdf_watermark.is_some()
            || settings.native.pdf_bates.is_some());
    let needs_variables = writer_options.template.is_some()
        || !settings.variables.is_empty()
        || has_lua_filter
        || embedded_pdf
        || pdf_plan.is_some()
        || matches!(writer, OutputWriter::Script(..))
        || is_binary_format(&to_spec.name)
        || (to_spec.name == "ms" && settings.pdf_engine.is_some())
        || has_native_writer_vars;
    if needs_variables {
        let curdir = context.host().working_directory().unwrap_or_default();
        writer_options.variables = crate::template::variables(
            settings,
            inputs,
            &includes,
            &curdir,
            context.limits.max_nesting_depth,
        )?;
        if mode.is_native() {
            native_steps::apply_native_variables(&mut writer_options.variables, &settings.native);
        }
        let pdf_engine = pdf_plan.as_ref().map(|plan| plan.program()).or_else(|| {
            settings
                .pdf_engine
                .as_deref()
                .filter(|_| to_spec.name == "ms")
        });
        if let Some(engine) = pdf_engine
            && writer_options.variables.get("pdf-engine").is_none()
        {
            writer_options
                .variables
                .insert("pdf-engine", weavon_templates::Val::text(engine));
        }
    }
    // The writer options as a Lua filter sees them: the option defaults of
    // Pandoc for a format without default extensions and `gfm` (I-CLI-54),
    // and no number offset when the command line gives none (oracle matrix
    // `tests/data/lua-options.json`). Allocated only when a Lua filter runs.
    let lua_writer_options = has_lua_filter.then(|| {
        let mut options = writer_options.clone();
        if weavon::default_extensions(&to_spec.name).is_empty() || to_spec.name == "gfm" {
            options.extensions.enable(Extension::AutoIdentifiers);
        }
        if settings.number_offset == [0, 0, 0, 0, 0, 0] {
            options.number_offset.clear();
        }
        options
    });
    for filter in &settings.filters {
        doc = match filter {
            Filter::Json(path) => crate::filter::run(
                path,
                &doc,
                std::slice::from_ref(&to_spec.name),
                data_dir,
                &reader_options,
                settings.native.effective_filter_api(),
                context,
            )?,
            Filter::Lua(path) => {
                let options = crate::lua::Options {
                    reader: &reader_options,
                    writer: lua_writer_options.as_ref().unwrap_or(&writer_options),
                };
                crate::lua::run(
                    path,
                    &mut doc,
                    &to_spec.name,
                    settings,
                    data_dir,
                    options,
                    context,
                )?;
                doc
            }
            Filter::Citeproc => {
                run_citeproc(
                    &mut doc,
                    settings,
                    &reader_options,
                    &from_spec.name,
                    context,
                )?;
                doc
            }
        };
    }
    let stream_json =
        can_stream_json && matches!(writer, OutputWriter::Builtin(_)) && to_spec.name == "json";
    if stream_json {
        context.set_translations(None);
    } else {
        load_translations(
            document_language(&doc).as_deref(),
            Phase::Writer,
            data_dir,
            context,
        );
    }
    // Pandoc shifts the headings after the filters.
    shift_headings(&mut doc, settings.shift_heading_level_by);
    if mode.is_native() {
        native_steps::clean(&mut doc, &settings.native, &to_spec.name);
        if let Some(hook) = post_process {
            hook(&mut doc, context)?;
        }
    }
    if let Some(slot) = capture {
        *slot = Some(doc.clone());
    }
    if let Some(loss) = loss {
        // When no step changed the document, the writer replays the source
        // package, so the comments, changes and drawings of the package stay.
        let replayed = writer_options.reference_doc.is_none()
            && settings.extract_media.is_none()
            && settings.slide_level.is_none()
            && settings.template.is_none()
            && !writer_options.table_of_contents
            && !writer_options.number_sections
            && read_state.is_some_and(|(hash, meta)| {
                hash == weavon::OfficeShadow::hash_blocks(&doc.blocks) && meta == doc.meta
            });
        if !replayed {
            loss.events.append(&mut office_events);
            let options = weavon::audit::AuditOptions {
                target: loss.writer.clone(),
                citations_processed: citeproc_enabled,
                media_dirs: media_dirs(settings, inputs),
            };
            loss.events
                .extend(weavon::audit::analyze_document(&doc, &options, context));
        }
    }
    let latex_media_output =
        mode.is_native() && matches!(to_spec.name.as_str(), "latex" | "beamer");
    if let Some(dir) = &settings.extract_media {
        extract_media(dir, &mut doc, settings, context)?;
        if latex_media_output {
            native_steps::alias_extracted_latex_svgs(dir, context);
        }
    }
    // Pandoc reports `NoLangSpecified` and `NoTitleElement` after the
    // messages of the writer and before `LoadedResource` of
    // `--embed-resources`. The checks run now because the template needs
    // `pagetitle`, so their messages wait until the writer is done.
    context.hold_messages();
    if is_html_format(&to_spec.name) && writer_options.template.is_some() {
        if template_refs.lang {
            crate::template::warn_missing_lang(&writer_options.variables, &doc, context);
        }
        if template_refs.pagetitle {
            crate::template::page_title_fallback(&mut writer_options.variables, &doc, context);
        }
    }
    let mut template_messages = context.release_messages();
    let mut report_template_messages = |context: &mut Context| {
        for message in template_messages.drain(..) {
            context.report(message);
        }
    };
    if embedded_pdf {
        apply_embedded_pdf_css(settings, &mut writer_options, context)?;
        return write_embedded_pdf_output(
            &doc,
            &writer_options,
            settings,
            &mut template_messages,
            context,
        );
    }
    if let Some(plan) = pdf_plan {
        return write_external_pdf_output(
            &plan,
            &doc,
            &mut writer,
            &writer_options,
            settings,
            &mut template_messages,
            context,
        );
    }
    // Stream built-in `-t json` directly into a 64 KiB BufWriter so peak RSS
    // does not double while the Pandoc AST is still live.
    if stream_json {
        finalize_log_and_warnings(settings, context)?;
        stream_json_output(&doc, output, standalone, settings.eol)?;
        if mode.is_native() {
            native_steps::print_diagnostics(&settings.native, context, None);
        }
        if process_exits {
            std::mem::forget(doc);
        }
        return Ok(Converted::Streamed);
    }
    // The process ends after this write, so the layout trees of a built-in
    // writer need not be freed. A Lua writer can make many trees in a loop,
    // so its trees are freed.
    if process_exits && matches!(writer, OutputWriter::Builtin(_)) {
        weavon_layout::set_skip_drop_on_exit(true);
    }
    let mut before_latex_media: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    if latex_media_output {
        for (k, _) in context.media.iter() {
            before_latex_media.insert(k.to_string());
        }
    }
    let written = writer.write(&doc, &writer_options, context);
    report_template_messages(context);
    let written = written?;
    let bytes = match written {
        Output::Text(text) => {
            if latex_media_output {
                native_steps::write_latex_media_pngs(
                    &before_latex_media,
                    settings,
                    output,
                    context,
                )?;
            }
            let mut text = text.into_string();
            if settings.embed_resources && supports_embed_resources(&to_spec.name) {
                text = weavon_embed::embed_resources(&text, context)?;
            }
            let empty_bibliography =
                text.is_empty() && matches!(to_spec.name.as_str(), "bibtex" | "biblatex");
            if !standalone && !empty_bibliography && !text.ends_with('\n') {
                text.push('\n');
            }
            if settings.eol.is_crlf() {
                text = text.replace('\n', "\r\n");
            }
            text.into_bytes()
        }
        Output::Binary(bytes) => bytes,
    };
    if process_exits {
        std::mem::forget(doc);
    }
    if to_spec.name == "chunkedhtml" {
        return Ok(Converted::ChunkedHtml(bytes));
    }
    Ok(Converted::Bytes(bytes))
}

fn has_pdf_assembly_options(native: &crate::native::NativeSettings) -> bool {
    !native.pdf_prepend.is_empty()
        || !native.pdf_append.is_empty()
        || native.pdf_watermark.is_some()
        || native.pdf_bates.is_some()
}

#[cold]
#[inline(never)]
fn pdf_assembly_requires_embedded_err(mention_pdf_output: bool) -> Error {
    crate::opt_err(if mention_pdf_output {
        "--pdf-prepend, --pdf-append, --pdf-watermark, and --pdf-bates require PDF output with --pdf-engine=embedded."
    } else {
        "--pdf-prepend, --pdf-append, --pdf-watermark, and --pdf-bates require --pdf-engine=embedded."
    })
}

#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn read_cached_document(
    pc: &weavon::cache::PersistentCache,
    inputs: &[String],
    from_name: &str,
    settings: &Settings,
    data_dir: &str,
    reader: &mut InputReader,
    reader_options: &ReaderOptions,
    apply_east_asian: bool,
    file_metadata: &mut Option<weavon::ast::Meta>,
    build_dep_hash: Option<&str>,
    already_expanded_include: &mut bool,
    already_applied_metadata: &mut bool,
    include_deps: &mut Vec<weavon::cache::DepDigest>,
    context: &mut Context,
) -> Result<Pandoc> {
    let raw = read_inputs(inputs, None, context)?;
    let file_meta_json = weavon::ast::json::to_json(&Pandoc {
        meta: file_metadata.clone().unwrap_or_default(),
        blocks: Vec::new(),
    });
    let mut cli_meta_doc = Pandoc::default();
    apply_metadata(&mut cli_meta_doc, weavon::ast::Meta::default(), settings);
    add_citation_metadata(&mut cli_meta_doc, settings);
    native_steps::apply_native_metadata(&mut cli_meta_doc, &settings.native);
    let cli_meta_json = weavon::ast::json::to_json(&cli_meta_doc);
    let ast_key = ast_cache_key(
        from_name,
        reader_options,
        settings,
        data_dir,
        apply_east_asian,
        &file_meta_json,
        &cli_meta_json,
        &raw,
        build_dep_hash,
    );
    if let Some(cached) = pc.get_ast(&ast_key) {
        *already_expanded_include = true;
        *already_applied_metadata = true;
        *include_deps = cached.deps;
        return Ok(cached.document);
    }
    read_sandbox_named_files(settings, context)?;
    let log_len_before = context.log().len();
    let diag_len_before = context.diagnostics().len();
    let (parsed_and_included, recorded) = record_host_reads(context, |ctx| {
        load_translations(
            reader_language(settings).as_deref(),
            Phase::Reader,
            data_dir,
            ctx,
        );
        let mut parsed = reader.read(from_name, settings, raw, reader_options, ctx)?;
        if apply_east_asian {
            remove_east_asian_line_breaks(&mut parsed);
        }
        apply_metadata(
            &mut parsed,
            file_metadata.take().unwrap_or_default(),
            settings,
        );
        add_citation_metadata(&mut parsed, settings);
        native_steps::apply_native_metadata(&mut parsed, &settings.native);
        let mut included_files = Vec::new();
        if reader_options.extensions.contains(Extension::XInclude) {
            let include = weavon::include::IncludeOptions {
                source_file: inputs.first().filter(|input| *input != "-").cloned(),
                reader_options: reader_options.clone(),
                root: settings.native.include_root.clone(),
                allow_outside_root: settings.native.allow_include_outside,
                ..weavon::include::IncludeOptions::default()
            };
            included_files = weavon::include::expand_includes(&mut parsed, &include, ctx)?;
        }
        Ok::<_, weavon::Error>((parsed, included_files))
    });
    let (parsed, included_files) = parsed_and_included?;
    *already_applied_metadata = true;
    if reader_options.extensions.contains(Extension::XInclude) {
        *already_expanded_include = true;
    }
    let deps_opt = finalize_recorded_deps(&recorded, &included_files);
    let has_media_or_shadow = !context.media.is_empty() || context.office_shadow.is_some();
    let has_warning_or_error = context.log()[log_len_before..]
        .iter()
        .any(|message| message.level() <= Verbosity::Warning)
        || context.diagnostics()[diag_len_before..].iter().any(|d| {
            matches!(
                d.severity,
                weavon::Severity::Warning | weavon::Severity::Error
            )
        });
    if let Some(deps) = deps_opt {
        if !has_media_or_shadow && !has_warning_or_error {
            let _ = pc.put_ast_borrowed(&ast_key, &parsed, &included_files, &deps);
        }
        *include_deps = deps;
    }
    Ok(parsed)
}

#[cold]
#[inline(never)]
fn apply_embedded_pdf_css(
    settings: &Settings,
    writer_options: &mut WriterOptions,
    context: &mut Context,
) -> Result<()> {
    if settings.css.is_empty() {
        return Ok(());
    }
    const MAX_PDF_CSS_BYTES: usize = 1 << 20;
    let mut combined = String::new();
    for css_ref in &settings.css {
        let trimmed = css_ref.trim();
        if trimmed.is_empty() {
            continue;
        }
        if is_http_url(trimmed) || trimmed.contains("://") {
            context.emit_diagnostic(weavon::Diagnostic::warning(
                "W_PDF_CSS_UNAVAILABLE",
                weavon_data::concat3(
                    "The embedded PDF engine cannot read remote style sheet ",
                    trimmed,
                    ".",
                ),
            ));
            continue;
        }
        let bytes = context
            .host()
            .read_regular_file(trimmed, Some(MAX_PDF_CSS_BYTES))
            .map_err(|err| {
                crate::native::hints::io_error_for_mode(
                    settings.native.mode,
                    trimmed,
                    "withBinaryFile",
                    &err,
                )
            })?;
        combined.push_str(&String::from_utf8_lossy(&bytes));
        combined.push('\n');
    }
    if let Some(existing) = writer_options.variables.get("pdf-css") {
        let existing_text = match existing {
            weavon_templates::Val::Simple(doc) => doc.render(None),
            weavon_templates::Val::List(items) => items
                .iter()
                .filter_map(|item| match item {
                    weavon_templates::Val::Simple(doc) => Some(doc.render(None)),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        let trimmed = existing_text.trim();
        if !trimmed.is_empty() {
            if !trimmed.contains('{') && trimmed.to_ascii_lowercase().ends_with(".css") {
                match context
                    .host()
                    .read_regular_file(trimmed, Some(MAX_PDF_CSS_BYTES))
                {
                    Ok(bytes) => {
                        combined.push_str(&String::from_utf8_lossy(&bytes));
                        combined.push('\n');
                    }
                    Err(_) => {
                        context.emit_diagnostic(weavon::Diagnostic::warning(
                            "W_PDF_CSS_UNAVAILABLE",
                            weavon_data::concat3(
                                "The embedded PDF engine cannot read the style sheet ",
                                trimmed,
                                ".",
                            ),
                        ));
                    }
                }
            } else {
                combined.push_str(trimmed);
                combined.push('\n');
            }
        }
    }
    if !combined.is_empty() {
        writer_options
            .variables
            .insert("pdf-css", weavon_templates::Val::text(combined));
    }
    Ok(())
}

#[cold]
#[inline(never)]
fn write_embedded_pdf_output(
    doc: &Pandoc,
    writer_options: &WriterOptions,
    settings: &Settings,
    template_messages: &mut Vec<LogMessage>,
    context: &mut Context,
) -> Result<Converted> {
    let max_attach = usize::try_from(context.limits.max_input_size)
        .unwrap_or(weavon_pdf::MAX_ASSEMBLY_BYTES)
        .min(weavon_pdf::MAX_ASSEMBLY_BYTES);
    let mut remaining_bytes = max_attach;
    let mut prepend_pdfs = Vec::with_capacity(settings.native.pdf_prepend.len());
    for path in &settings.native.pdf_prepend {
        let bytes = resources::read_pdf_attachment(path, remaining_bytes)?;
        remaining_bytes = remaining_bytes.saturating_sub(bytes.len());
        prepend_pdfs.push(bytes);
    }
    let mut append_pdfs = Vec::with_capacity(settings.native.pdf_append.len());
    for path in &settings.native.pdf_append {
        let bytes = resources::read_pdf_attachment(path, remaining_bytes)?;
        remaining_bytes = remaining_bytes.saturating_sub(bytes.len());
        append_pdfs.push(bytes);
    }
    let result = weavon_pdf::write_embedded_pdf_from_writer_options_with_assembly(
        doc,
        writer_options,
        prepend_pdfs,
        append_pdfs,
        context,
    );
    for message in template_messages.drain(..) {
        context.report(message);
    }
    let pdf_bytes = result?;
    if let Some(standard) = effective_pdf_check_standard(&settings.native) {
        run_pdf_compliance_gate(&pdf_bytes, standard, settings, context)?;
    }
    Ok(Converted::Bytes(pdf_bytes))
}

#[cold]
#[inline(never)]
fn write_external_pdf_output(
    plan: &weavon_pdf::PdfPlan,
    doc: &Pandoc,
    writer: &mut OutputWriter,
    writer_options: &WriterOptions,
    settings: &Settings,
    template_messages: &mut Vec<LogMessage>,
    context: &mut Context,
) -> Result<Converted> {
    if has_pdf_assembly_options(&settings.native) {
        return Err(pdf_assembly_requires_embedded_err(false));
    }
    let mut variables = std::collections::BTreeMap::new();
    for (name, value) in &writer_options.variables.0 {
        if let weavon_templates::Val::Simple(text) = value {
            variables.insert(name.as_str().into(), text.render(None).into());
        }
    }
    let engine_arguments: Vec<weavon::ast::Text> = settings
        .pdf_engine_opts
        .iter()
        .map(|s| s.as_str().into())
        .collect();
    let result = weavon_pdf::make_pdf(
        plan,
        doc,
        writer_options,
        context,
        &mut weavon::NativeHost,
        weavon_pdf::PdfOptions {
            engine_arguments: &engine_arguments,
            variables,
            stderr: Some(&mut std::io::stderr()),
        },
        |doc, options, context| {
            let output = writer.write(doc, options, context);
            for message in template_messages.drain(..) {
                context.report(message);
            }
            output
        },
    );
    for message in template_messages.drain(..) {
        context.report(message);
    }
    let pdf_bytes = result?;
    if let Some(standard) = effective_pdf_check_standard(&settings.native) {
        run_pdf_compliance_gate(&pdf_bytes, standard, settings, context)?;
    }
    Ok(Converted::Bytes(pdf_bytes))
}

fn effective_pdf_check_standard(
    native: &crate::native::NativeSettings,
) -> Option<crate::native::PdfCheckTarget> {
    let requested = native.pdf_check?;
    if native.pdf_check_explicit {
        return Some(requested);
    }
    match native.pdf_standard.as_deref() {
        Some(raw) if raw != "none" => crate::native::parse_pdf_check(raw).ok().or(Some(requested)),
        _ => Some(requested),
    }
}

#[cold]
#[inline(never)]
fn emit_pdf_check_failure(
    report: &crate::native::CliComplianceReport,
    context: &mut Context,
) -> Error {
    for check in report.checks.iter().filter(|c| !c.passed) {
        let code = weavon_data::concat2(
            "E_PDF_CHECK_",
            &check.id.replace('.', "_").to_ascii_uppercase(),
        );
        let msg = weavon_data::concat3(&check.id, ": ", &check.message);
        context.emit_diagnostic(weavon::Diagnostic::error(code, msg));
    }
    Error::Pdf(
        weavon_data::concat3("PDF compliance check (", report.standard_label, ") failed.").into(),
    )
}

#[cold]
#[inline(never)]
fn run_standalone_pdf_check(
    input: &str,
    standard: crate::native::PdfCheckTarget,
    settings: &Settings,
    context: &mut Context,
) -> Result<Converted> {
    let limit = usize::try_from(context.limits.max_input_size)
        .unwrap_or(weavon_pdf::MAX_ASSEMBLY_BYTES)
        .min(weavon_pdf::MAX_ASSEMBLY_BYTES);
    let bytes = resources::read_pdf_file(input, limit, "--pdf-check")?;
    let report = standard.check(&bytes);
    let report_text = if settings.native.diagnostics == Some(weavon::DiagnosticFormat::Json) {
        report.format_json()
    } else {
        report.format_human()
    };
    if !report.passed {
        return Err(emit_pdf_check_failure(&report, context));
    }
    Ok(Converted::Bytes(report_text.into_bytes()))
}

#[cold]
#[inline(never)]
fn run_pdf_compliance_gate(
    pdf_bytes: &[u8],
    standard: crate::native::PdfCheckTarget,
    settings: &Settings,
    context: &mut Context,
) -> Result<()> {
    let report = standard.check(pdf_bytes);
    if !report.passed {
        return Err(emit_pdf_check_failure(&report, context));
    }
    let machine_diagnostics = matches!(
        settings.native.diagnostics,
        Some(weavon::DiagnosticFormat::Json | weavon::DiagnosticFormat::Sarif)
    );
    if !machine_diagnostics && settings.verbosity >= Verbosity::Warning {
        let _ = std::io::stderr().write_all(report.format_human().as_bytes());
    }
    Ok(())
}

/// Returns `true` when a `json` -> `json` conversion has no options, filters,
/// metadata overrides, or transforms that can alter the document or its JSON
/// encoding, so a validated canonical Pandoc JSON input can pass straight
/// through verbatim.
#[expect(
    clippy::too_many_arguments,
    reason = "checks every conversion flag that can alter AST or JSON output"
)]
fn can_passthrough_json(
    settings: &Settings,
    from: &str,
    to: &str,
    reader: &InputReader,
    writer: &OutputWriter,
    reader_options: &ReaderOptions,
    raw: &[RawInput],
    standalone: bool,
    apply_east_asian: bool,
    capture: &Option<&mut Option<Pandoc>>,
    loss: &Option<&mut LossCapture>,
    post_process: &Option<PostProcessHook<'_>>,
) -> bool {
    if from != "json"
        || to != "json"
        || !reader.is_builtin()
        || !matches!(writer, OutputWriter::Builtin(_))
        || raw.len() != 1
        || standalone
        || settings.eol.is_crlf()
        || apply_east_asian
        || capture.is_some()
        || loss.is_some()
        || post_process.is_some()
        || !settings.filters.is_empty()
        || !settings.metadata.is_empty()
        || !settings.metadata_files.is_empty()
        || !settings.bibliography.is_empty()
        || settings.csl.is_some()
        || settings.citation_abbreviations.is_some()
        || !settings.citation_abbreviations_options.is_empty()
        || !settings.variables.is_empty()
        || settings.shift_heading_level_by != 0
        || settings.strip_comments
        || settings.extract_media.is_some()
        || settings.template.is_some()
        || !settings.include_in_header.is_empty()
        || !settings.include_before_body.is_empty()
        || !settings.include_after_body.is_empty()
    {
        return false;
    }
    if settings.native.mode.is_native() {
        let n = &settings.native;
        if n.clean
            || n.base_url.is_some()
            || n.loss_report.is_some()
            || n.diagnostics.is_some()
            || n.docx_live_fields
            || n.pdf_preset.is_some()
            || n.pdf_standard.is_some()
            || n.pdf_fallback.is_some()
            || n.pdf_watermark.is_some()
            || n.pdf_bates.is_some()
            || n.resolve_citations != weavon::citations_lock::ResolveCitationsMode::Off
            || reader_options.extensions.contains(Extension::XInclude)
            || reader_options.extensions.contains(Extension::XDiagrams)
            || reader_options.extensions.contains(Extension::XCharts)
            || reader_options.extensions.contains(Extension::XCrossref)
        {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod json_passthrough_tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use weavon::PureHost;

    fn run_json_to_json(
        files: &[(&str, &[u8])],
        inputs: &[&str],
        configure: impl FnOnce(&mut Settings),
    ) -> Result<Vec<u8>> {
        let mut host = PureHost::default();
        for (name, bytes) in files {
            host.files.insert((*name).into(), (*bytes).to_vec());
        }
        let mut context = Context::new(Box::new(host));
        context.limits.max_nesting_depth = crate::CLI_MAX_NESTING_DEPTH;
        let mut settings = Settings {
            from: Some("json".into()),
            to: Some("json".into()),
            eol: Eol::Lf,
            ..Settings::default()
        };
        configure(&mut settings);
        context.set_compat_mode(settings.native.mode);
        let inputs: Vec<String> = inputs.iter().map(|s| (*s).to_owned()).collect();
        convert(
            &settings,
            &inputs,
            "/nonexistent",
            &mut context,
            Captures::default(),
            None,
            false,
            false,
        )
        .map(Converted::into_bytes)
    }

    #[test]
    fn canonical_json_passthrough_matches_decode_encode_with_and_without_newline() {
        let canonical = br#"{"pandoc-api-version":[1,23,1,2],"meta":{"a":{"t":"MetaBool","c":true},"b":{"t":"MetaString","c":"hi"}},"blocks":[{"t":"Header","c":[1,["h",[],[]],[{"t":"Str","c":"Title"}]]},{"t":"Para","c":[{"t":"Str","c":"Hello"},{"t":"Space"},{"t":"Str","c":"world!"}]}]}"#;
        let mut with_nl = canonical.to_vec();
        with_nl.push(b'\n');

        let out_no_nl = run_json_to_json(&[("in.json", canonical)], &["in.json"], |_| {}).unwrap();
        let out_with_nl = run_json_to_json(&[("in.json", &with_nl)], &["in.json"], |_| {}).unwrap();
        assert_eq!(out_no_nl, with_nl);
        assert_eq!(out_with_nl, with_nl);
    }

    #[test]
    fn non_canonical_inputs_fall_back_and_normalize_identically() {
        let cases: &[(&[u8], &str)] = &[
            // Extra whitespace
            (
                br#" { "pandoc-api-version" : [1, 23, 1, 2], "meta" : {}, "blocks" : [] } "#,
                "{\"pandoc-api-version\":[1,23,1,2],\"meta\":{},\"blocks\":[]}\n",
            ),
            // Unsorted MetaMap keys
            (
                br#"{"pandoc-api-version":[1,23,1,2],"meta":{"b":{"t":"MetaBool","c":true},"a":{"t":"MetaBool","c":false}},"blocks":[]}"#,
                "{\"pandoc-api-version\":[1,23,1,2],\"meta\":{\"a\":{\"t\":\"MetaBool\",\"c\":false},\"b\":{\"t\":\"MetaBool\",\"c\":true}},\"blocks\":[]}\n",
            ),
            // Duplicate MetaMap keys (first wins as in Pandoc)
            (
                br#"{"pandoc-api-version":[1,23,1,2],"meta":{"a":{"t":"MetaBool","c":true},"a":{"t":"MetaBool","c":false}},"blocks":[]}"#,
                "{\"pandoc-api-version\":[1,23,1,2],\"meta\":{\"a\":{\"t\":\"MetaBool\",\"c\":true}},\"blocks\":[]}\n",
            ),
            // Older compatible 1.23 API version rewritten to 1.23.1.2
            (
                br#"{"pandoc-api-version":[1,23,1],"meta":{},"blocks":[]}"#,
                "{\"pandoc-api-version\":[1,23,1,2],\"meta\":{},\"blocks\":[]}\n",
            ),
            // Escaped solidus normalized to raw '/'
            (
                br#"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a\/b"}]}]}"#,
                "{\"pandoc-api-version\":[1,23,1,2],\"meta\":{},\"blocks\":[{\"t\":\"Para\",\"c\":[{\"t\":\"Str\",\"c\":\"a/b\"}]}]}\n",
            ),
            // Non-canonical float normalized by show_double
            (
                br#"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidth","c":1.00}]],[["",[],[]],[]],[],[["",[],[]],[]]]}]}"#,
                "{\"pandoc-api-version\":[1,23,1,2],\"meta\":{},\"blocks\":[{\"t\":\"Table\",\"c\":[[\"\",[],[]],[null,[]],[[{\"t\":\"AlignDefault\"},{\"t\":\"ColWidth\",\"c\":1.0}]],[[\"\",[],[]],[]],[],[[\"\",[],[]],[]]]}]}\n",
            ),
        ];
        for &(input, expected) in cases {
            let out = run_json_to_json(&[("in.json", input)], &["in.json"], |_| {}).unwrap();
            assert_eq!(String::from_utf8(out).unwrap(), expected);
        }
    }

    #[test]
    fn invalid_and_incompatible_json_preserve_exact_errors() {
        let old = br#"{"pandoc-api-version":[1,22,2],"meta":{},"blocks":[]}"#;
        let err = run_json_to_json(&[("in.json", old)], &["in.json"], |_| {}).unwrap_err();
        assert_eq!(
            err.to_string(),
            "JSON parse error: Error in $: Incompatible API versions: encoded with [1,22,2] but attempted to decode with [1,23,1,2]."
        );

        let bad = br#"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Nonsense"}]}"#;
        let err = run_json_to_json(&[("in.json", bad)], &["in.json"], |_| {}).unwrap_err();
        assert!(
            err.to_string()
                .starts_with("JSON parse error: Error in $.blocks[0]:"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn metadata_transform_standalone_and_crlf_bypass_passthrough() {
        let canonical = br#"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Header","c":[1,["h",[],[]],[{"t":"Str","c":"H"}]]}]}"#;

        // -M override
        let out = run_json_to_json(&[("in.json", canonical)], &["in.json"], |s| {
            s.metadata
                .push(("title".into(), MetaValue::MetaString("T".into())));
        })
        .unwrap();
        assert!(String::from_utf8(out).unwrap().contains("\"title\""));

        // --shift-heading-level-by=1
        let out = run_json_to_json(&[("in.json", canonical)], &["in.json"], |s| {
            s.shift_heading_level_by = 1;
        })
        .unwrap();
        assert!(
            String::from_utf8(out)
                .unwrap()
                .contains("\"Header\",\"c\":[2,")
        );

        // --standalone omits trailing newline
        let out = run_json_to_json(&[("in.json", canonical)], &["in.json"], |s| {
            s.standalone = true;
        })
        .unwrap();
        assert_eq!(out, canonical);

        // --eol=crlf emits \r\n
        let out = run_json_to_json(&[("in.json", canonical)], &["in.json"], |s| {
            s.eol = Eol::Crlf;
        })
        .unwrap();
        assert!(out.ends_with(b"\r\n"));

        // Multiple JSON inputs merge rather than passing through only the first
        let a = br#"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"HorizontalRule"}]}"#;
        let b = br#"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[]}]}"#;
        let out = run_json_to_json(
            &[("a.json", a), ("b.json", b)],
            &["a.json", "b.json"],
            |_| {},
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "{\"pandoc-api-version\":[1,23,1,2],\"meta\":{},\"blocks\":[{\"t\":\"HorizontalRule\"},{\"t\":\"Para\",\"c\":[]}]}\n"
        );

        // Filters (--filter / --lua-filter / --citeproc) bypass pass-through
        let err = run_json_to_json(&[("in.json", canonical)], &["in.json"], |s| {
            s.filters.push(Filter::Json("nonexistent-filter".into()));
        })
        .unwrap_err();
        assert!(
            err.to_string().contains("nonexistent-filter"),
            "filter should run instead of passing through: {err}"
        );
    }

    #[test]
    fn recorded_dependency_digest_prevents_toctou_stale_cache_hits() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = std::env::temp_dir().join(format!("weavon-toctou-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dep_path = dir.join("inc.md");
        std::fs::write(&dep_path, b"version A\n").unwrap();
        let dep_str = dep_path.to_string_lossy().into_owned();

        // A deterministic host that serves version A from disk and immediately
        // mutates the backing file on disk to version B before returning.
        struct MutatingHost {
            target: String,
            reads: Arc<AtomicUsize>,
        }
        impl weavon::Host for MutatingHost {
            fn read_file(&mut self, path: &str) -> std::io::Result<Vec<u8>> {
                self.read_file_limited(path, usize::MAX)
            }
            fn read_file_limited(&mut self, path: &str, _max: usize) -> std::io::Result<Vec<u8>> {
                let n = self.reads.fetch_add(1, Ordering::Relaxed);
                let bytes = std::fs::read(path)?;
                if path == self.target && n == 0 {
                    std::fs::write(path, b"version B\n")?;
                }
                Ok(bytes)
            }
        }

        let reads = Arc::new(AtomicUsize::new(0));
        let mut ctx = Context::new(Box::new(MutatingHost {
            target: dep_str.clone(),
            reads: Arc::clone(&reads),
        }));
        let (bytes, recorded) = record_host_reads(&mut ctx, |c| {
            c.host().read_file_limited(&dep_str, 1024).unwrap()
        });
        assert_eq!(bytes, b"version A\n");
        assert_eq!(reads.load(Ordering::Relaxed), 1);

        // Digest must come from the returned bytes ("version A\n"), NOT a second
        // disk read (which now contains "version B\n").
        let deps = finalize_recorded_deps(&recorded, std::slice::from_ref(&dep_str))
            .expect("consistent dep");
        assert_eq!(deps.len(), 1);
        assert_eq!(deps[0].sha256, weavon::shared::sha256_hex(b"version A\n"));

        // Storing an AST with those deps must MISS when queried against disk ("version B\n").
        let pc = weavon::cache::PersistentCache::open(dir.join("cache")).unwrap();
        let key = weavon::cache::CacheKeyBuilder::new("ast")
            .field_str("test", "toctou")
            .finish();
        pc.put_ast_borrowed(
            &key,
            &Pandoc::default(),
            std::slice::from_ref(&dep_str),
            &deps,
        )
        .unwrap();
        assert!(
            pc.get_ast(&key).is_none(),
            "stale AST from version A must never become a cache hit for version B"
        );

        // Two disagreeing reads of the same file during one conversion must refuse caching.
        let mut disagree_host = weavon::PureHost::default();
        disagree_host
            .files
            .insert("part.md".into(), b"first".to_vec());
        struct FlipHost(usize);
        impl weavon::Host for FlipHost {
            fn read_file(&mut self, _path: &str) -> std::io::Result<Vec<u8>> {
                self.0 += 1;
                Ok(if self.0 == 1 {
                    b"first".to_vec()
                } else {
                    b"second".to_vec()
                })
            }
        }
        let mut ctx2 = Context::new(Box::new(FlipHost(0)));
        let (_, recorded2) = record_host_reads(&mut ctx2, |c| {
            let _ = c.host().read_file("part.md").unwrap();
            let _ = c.host().read_file("part.md").unwrap();
        });
        assert!(
            finalize_recorded_deps(&recorded2, &["part.md".to_owned()]).is_none(),
            "disagreeing reads must skip cache storage"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
