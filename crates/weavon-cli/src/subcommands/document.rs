//! Reading one document for a subcommand, in native mode.
//!
//! The input format is `-f`, else the file extension, else the result of
//! content sniffing. The native steps of the conversion run after the
//! reader: `x_include`, `x_crossref`, and the clean tree of `--clean`.

use crate::BoxError;
use crate::Result;
use std::path::{Component, Path, PathBuf};

use weavon::ast::Pandoc;
use weavon::crossref::{CrossrefOptions, chapters_from_meta, resolve_crossrefs};
use weavon::include::{IncludeOptions, expand_includes};
use weavon::rag::{clean_ast_for_llm, resolve_relative_urls};
use weavon::shared::IntoText;
use weavon::{
    CompatMode, Context, Error, Extension, Extensions, FormatId, FormatSpec, Reader, ReaderOptions,
    SniffedFormat, Source, SourceMap, Sources, formats,
};

use crate::convert::decode;
use crate::staged::{self, NewFolders, StagedFile, TEMPORARY};

const MAX_LINKS: u8 = 40;

/// How to read a document.
#[derive(Debug, Clone, Default)]
pub(super) struct LoadOptions<'a> {
    /// The input format with extension changes, for example `markdown+x_include`.
    pub(super) from: Option<&'a str>,
    /// HTML input keeps only the main article.
    pub(super) main_content: bool,
    /// Cleans the tree for a language model.
    pub(super) clean: bool,
    /// The base URL of relative links and images.
    pub(super) base_url: Option<&'a str>,
    pub(super) password: weavon::Password,
    pub(super) quiet: bool,
    pub(super) preserve_yaml_types: bool,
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
    let offline = crate::native::offline_from_env();
    let host = weavon::GuardedNativeHost::for_mode(CompatMode::Native, offline, &[]);
    let mut context = Context::new(host.boxed());
    context.set_compat_mode(CompatMode::Native);
    context.limits.max_nesting_depth = crate::CLI_MAX_NESTING_DEPTH;
    context
}

pub(super) fn run_context(sandbox: bool) -> Context {
    let mut native = native_context();
    if !sandbox {
        return native;
    }
    let mut host = weavon::PureHost::sandboxed();
    host.time = native.host().current_time();
    let mut context = Context::new(host.boxed());
    context.set_source_date_epoch(native.source_date_epoch());
    context.set_compat_mode(CompatMode::Native);
    context.limits.max_nesting_depth = crate::CLI_MAX_NESTING_DEPTH;
    context
}

/// Returns `true` for standard input: no path or `-`.
pub(super) fn is_stdin(path: Option<&str>) -> bool {
    path.is_none_or(|path| path == "-")
}

pub(super) fn refuse_output_over_input(input: &str, output: Option<&str>) -> Result<()> {
    if output.is_some_and(|path| {
        input != "-" && path != "-" && crate::convert::same_file(input.as_ref(), path.as_ref())
    }) {
        return Err(opt_err!("The output would replace the input."));
    }
    Ok(())
}

/// Reads the bytes of a file, or of standard input, up to the input size
/// limit of the context.
pub(super) fn read_bytes(path: Option<&str>, context: &mut Context) -> Result<Vec<u8>> {
    let limit = usize::try_from(context.limits.max_input_size).unwrap_or(usize::MAX);
    match path.filter(|_| !is_stdin(path)) {
        Some(path) => Ok(context
            .host()
            .read_file_limited(path, limit)
            .map_err(|error| crate::native::hints::native_io_error(path, &error))?),
        None => crate::convert::read_stdin_limited(context.limits.max_input_size),
    }
}

#[cold]
#[inline(never)]
pub(super) fn read_input(path: &str, sandbox: bool) -> Result<Vec<u8>> {
    let mut context = native_context();
    match sandbox && !is_stdin(Some(path)) {
        true => read_in_folder(path, context.limits.max_input_size),
        false => read_bytes(Some(path), &mut context),
    }
}

#[cold]
#[inline(never)]
pub(crate) fn read_in_folder(path: &str, limit: u64) -> Result<Vec<u8>> {
    match read_beneath_current_folder(path, limit) {
        Ok(CurrentFolder::Inside(bytes)) => Ok(bytes),
        Ok(CurrentFolder::Outside) => Err(outside_current_folder(path)),
        Err(error) => Err(crate::native::hints::native_io_error(path, &error).into()),
    }
}

pub(crate) enum CurrentFolder<T> {
    Inside(T),
    Outside,
}

pub(crate) fn read_beneath_current_folder(
    path: &str,
    limit: u64,
) -> std::io::Result<CurrentFolder<Vec<u8>>> {
    let CurrentFolder::Inside(below) = path_beneath_current_folder(path)? else {
        return Ok(CurrentFolder::Outside);
    };
    #[cfg(unix)]
    let file = open_beneath(nix::fcntl::AT_FDCWD, &below)?;
    #[cfg(not(unix))]
    let file = weavon::open_regular_nofollow(&below)?;
    read_regular(file, limit).map(CurrentFolder::Inside)
}

pub(super) fn refuse_outside_current_folder(path: &str) -> Result<()> {
    match path_beneath_current_folder(path) {
        Ok(CurrentFolder::Inside(_)) => Ok(()),
        Ok(CurrentFolder::Outside) => Err(outside_current_folder(path)),
        Err(error) => Err(crate::native::hints::native_io_error(path, &error).into()),
    }
}

pub(crate) fn is_in_current_folder(path: &str) -> bool {
    matches!(
        path_beneath_current_folder(path),
        Ok(CurrentFolder::Inside(_))
    )
}

/// A path that leaves the folder and comes back is outside, because the result
/// would show the names and the links of other folders.
#[cold]
#[inline(never)]
fn path_beneath_current_folder(path: &str) -> std::io::Result<CurrentFolder<PathBuf>> {
    let folder = std::env::current_dir()?.canonicalize()?;
    let mut links = MAX_LINKS;
    let below = follow_beneath(&folder, PathBuf::new(), Path::new(path), &mut links);
    let Some(below) = below else {
        return Ok(CurrentFolder::Outside);
    };
    let start = path.strip_suffix('.').unwrap_or(path);
    let names_folder = start.ends_with(std::path::is_separator);
    let found = || folder.join(&below).symlink_metadata();
    if names_folder && found().is_ok_and(|found| !found.is_dir()) {
        return Err(std::io::ErrorKind::NotADirectory.into());
    }
    Ok(CurrentFolder::Inside(below))
}

#[cold]
#[inline(never)]
fn follow_beneath(folder: &Path, below: PathBuf, path: &Path, links: &mut u8) -> Option<PathBuf> {
    let (below, rest) = match path.is_absolute() {
        true => (PathBuf::new(), strip_current_folder(folder, path)?),
        false => (below, path),
    };
    rest.components()
        .try_fold(below, |mut below, part| match part {
            Component::CurDir => Some(below),
            Component::ParentDir => below.pop().then_some(below),
            Component::Prefix(_) | Component::RootDir => None,
            Component::Normal(name) => {
                below.push(name);
                let Ok(target) = folder.join(&below).read_link() else {
                    return Some(below);
                };
                *links = links.checked_sub(1)?;
                below.pop();
                follow_beneath(folder, below, &target, links)
            }
        })
}

/// The shell keeps the name of a folder with its links in `PWD`. A link
/// directly below the root is a system link, for example `/tmp` on macOS.
#[cold]
#[inline(never)]
fn strip_current_folder<'a>(folder: &Path, path: &'a Path) -> Option<&'a Path> {
    let mut parts = path.components();
    let mut prefix = PathBuf::new();
    let mut has_link = false;
    loop {
        let part = parts.next()?;
        if part == Component::ParentDir {
            return None;
        }
        let is_below_root = prefix.has_root() && prefix.parent().is_none();
        prefix.push(part);
        if !prefix.is_absolute() {
            continue;
        }
        has_link |= !is_below_root && prefix.is_symlink();
        if prefix.canonicalize().is_ok_and(|real| real == folder) {
            let is_shell_name = || std::env::var_os("PWD").is_some_and(|name| prefix == *name);
            return (!has_link || is_shell_name()).then_some(parts.as_path());
        }
    }
}

fn outside_current_folder(path: &str) -> BoxError {
    Error::file(
        path,
        weavon::error::FileFailure::Permission,
        &std::io::ErrorKind::PermissionDenied.into(),
        say!("error: cannot read {}: it is outside the current folder. --sandbox reads only files in that folder.", path)
        .into_text(),
    )
    .into()
}

#[cold]
#[inline(never)]
fn read_regular(mut file: std::fs::File, limit: u64) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, ErrorKind};

    let data = file.metadata()?;
    if data.is_dir() {
        return Err(ErrorKind::IsADirectory.into());
    }
    if !data.is_file() {
        return Err(Error::other(cold!("it is not a regular file")));
    }
    let mut bytes = Vec::new();
    crate::read_at_most(&mut file, limit.saturating_add(1), &mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(ErrorKind::FileTooLarge.into());
    }
    Ok(bytes)
}

/// `O_NOFOLLOW` refuses a link only in the last part of a path, and a path can
/// change after its check.
#[cfg(unix)]
#[cold]
#[inline(never)]
pub(super) fn open_beneath(
    folder: std::os::fd::BorrowedFd<'_>,
    path: &std::path::Path,
) -> nix::Result<std::fs::File> {
    use nix::errno::Errno;
    use nix::fcntl::{OFlag, openat};
    use nix::sys::stat::Mode;
    use std::os::fd::{AsFd as _, OwnedFd};

    let flags = OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    let mut opened: Option<OwnedFd> = None;
    let mut parts = path.iter().peekable();
    while let Some(part) = parts.next() {
        let parent = opened.as_ref().map_or(folder, |folder| folder.as_fd());
        let kind = match parts.peek() {
            Some(_) => OFlag::O_DIRECTORY,
            // The open of a pipe waits for a writer.
            None => OFlag::O_NONBLOCK,
        };
        let open = || openat(parent, part, flags | kind, Mode::empty());
        let mut next = open();
        // The file system of macOS can give this error for a regular file.
        for _ in 0..2 {
            let again = matches!(next, Err(error) if error == Errno::from_raw(93));
            if cfg!(target_os = "macos") && again {
                next = open();
            }
        }
        opened = Some(next?);
    }
    opened.map(std::fs::File::from).ok_or(Errno::EISDIR)
}

const EMPTY_EXTRACTION: &str = "W_EMPTY_EXTRACTION";
const LATEX_CONTENT_SKIPPED: &str = "W_LATEX_CONTENT_SKIPPED";
pub(crate) const OMITTED_BY_OPTION: &str = "I_OMITTED_BY_OPTION";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ExtractionCoverage {
    pub(crate) missing_pages: Vec<u32>,
    pub(crate) missing_sections: Vec<String>,
    pub(crate) intentional_omissions: Vec<String>,
    pub(crate) empty_extraction: bool,
}

impl ExtractionCoverage {
    pub(crate) fn from_context(context: &Context) -> Self {
        Self::from_diagnostics_and_log(context.diagnostics(), context.log())
    }

    #[cfg(any(test, feature = "index"))]
    pub(crate) fn from_diagnostics(diagnostics: &[weavon::Diagnostic]) -> Self {
        Self::from_diagnostics_and_log(diagnostics, &[])
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn from_diagnostics_and_log(
        diagnostics: &[weavon::Diagnostic],
        log: &[weavon::LogMessage],
    ) -> Self {
        let mut coverage = Self::default();
        for d in diagnostics {
            match d.code.as_str() {
                EMPTY_EXTRACTION => coverage.empty_extraction = true,
                weavon_pdf::SCANNED_PAGE_DIAGNOSTIC_CODE
                | weavon_pdf::PAGE_TRUNCATED_DIAGNOSTIC_CODE
                | weavon_pdf::STREAM_SKIPPED_DIAGNOSTIC_CODE => {
                    if let Some(page) = parse_diagnostic_page(&d.message) {
                        if !coverage.missing_pages.contains(&page) {
                            coverage.missing_pages.push(page);
                        }
                    } else {
                        push_unique(&mut coverage.missing_sections, d.message.clone());
                    }
                }
                LATEX_CONTENT_SKIPPED => {
                    push_unique(&mut coverage.missing_sections, d.message.clone());
                }
                OMITTED_BY_OPTION => {
                    push_unique(&mut coverage.intentional_omissions, d.message.clone());
                }
                _ => {}
            }
        }
        for entry in log {
            let pair = match entry {
                weavon::LogMessage::CouldNotLoadIncludeFile(path, pos) => Some(("load", path, pos)),
                weavon::LogMessage::CouldNotParseIncludeFile(path, pos) => {
                    Some(("parse", path, pos))
                }
                _ => None,
            };
            if let Some((action, path, pos)) = pair {
                push_unique(
                    &mut coverage.missing_sections,
                    include_failure_message(action, path, pos),
                );
            }
        }
        coverage.missing_pages.sort_unstable();
        coverage
    }

    pub(crate) fn has_missing(&self) -> bool {
        self.empty_extraction || !self.missing_pages.is_empty() || !self.missing_sections.is_empty()
    }

    pub(crate) fn has_intentional_omission(&self) -> bool {
        !self.intentional_omissions.is_empty()
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn completeness_str(
        &self,
        empty_source: bool,
        budget_truncated: bool,
    ) -> &'static str {
        if self.has_missing() {
            "missing_content"
        } else if budget_truncated {
            "budget_truncated"
        } else if self.has_intentional_omission() {
            "intentionally_omitted"
        } else if empty_source {
            "empty"
        } else {
            "complete"
        }
    }

    #[cfg(feature = "index")]
    #[cold]
    #[inline(never)]
    pub(crate) fn for_selected_page(&self, page: u32) -> Self {
        let mut missing_pages = Vec::new();
        if self.missing_pages.contains(&page) {
            missing_pages.push(page);
        }
        Self {
            missing_pages,
            missing_sections: filter_page_messages(&self.missing_sections, page),
            intentional_omissions: filter_page_messages(&self.intentional_omissions, page),
            empty_extraction: self.empty_extraction,
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn write_json_fields(
        &self,
        w: &mut weavon::ast::json::JsonWriter,
        complete: bool,
        completeness: &str,
    ) {
        w.field_bool("complete", complete)
            .field_str("completeness", completeness)
            .field("missing_pages", |w| {
                w.array(|w| {
                    for &page in &self.missing_pages {
                        w.item(|w| {
                            w.u64(u64::from(page));
                        });
                    }
                });
            });
        write_str_array(w, "missing_sections", &self.missing_sections);
        write_str_array(w, "intentional_omissions", &self.intentional_omissions);
    }

    #[cfg(feature = "index")]
    #[cold]
    #[inline(never)]
    pub(crate) fn summary(&self) -> String {
        if !self.missing_pages.is_empty() {
            let mut out = String::from("Missing or unreadable pages: ");
            for (i, &page) in self.missing_pages.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                weavon_data::push_u64(&mut out, u64::from(page));
            }
            out.push('.');
            return out;
        }
        if let Some(first) = self.missing_sections.first() {
            return first.clone();
        }
        "Text extraction was incomplete.".to_owned()
    }
}

#[cold]
#[inline(never)]
fn push_unique(items: &mut Vec<String>, item: String) {
    if !items.contains(&item) {
        items.push(item);
    }
}

#[cold]
#[inline(never)]
fn write_str_array(w: &mut weavon::ast::json::JsonWriter, field: &str, items: &[String]) {
    w.field(field, |w| {
        w.array(|w| {
            for item in items {
                w.item_str(item);
            }
        });
    });
}

#[cfg(feature = "index")]
#[cold]
#[inline(never)]
fn filter_page_messages(items: &[String], page: u32) -> Vec<String> {
    let mut out = Vec::new();
    for msg in items {
        if parse_diagnostic_page(msg).is_none_or(|p| p == page) {
            out.push(msg.clone());
        }
    }
    out
}

#[cold]
#[inline(never)]
fn include_failure_message(action: &str, path: &str, pos: &weavon::SourcePos) -> String {
    let mut msg = String::with_capacity(48 + path.len() + pos.source.len());
    msg.push_str("Could not ");
    msg.push_str(action);
    msg.push_str(" include file ");
    msg.push_str(path);
    if pos.line > 0 {
        msg.push_str(" at ");
        if !pos.source.is_empty() {
            msg.push_str(&pos.source);
            msg.push_str(", ");
        }
        msg.push_str("line ");
        weavon_data::push_u64(&mut msg, u64::from(pos.line));
        msg.push_str(", column ");
        weavon_data::push_u64(&mut msg, u64::from(pos.column));
    }
    msg.push('.');
    msg
}

#[cold]
#[inline(never)]
fn parse_diagnostic_page(message: &str) -> Option<u32> {
    let bytes = message.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let word = &bytes[start..i];
        if word.eq_ignore_ascii_case(b"page") || word.eq_ignore_ascii_case(b"slide") {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            let num_start = i;
            let mut val = 0u32;
            let mut overflow = false;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                match val
                    .checked_mul(10)
                    .and_then(|v| v.checked_add(u32::from(bytes[i] - b'0')))
                {
                    Some(v) => val = v,
                    None => overflow = true,
                }
                i += 1;
            }
            if i > num_start && !overflow && val > 0 {
                return Some(val);
            }
        }
    }
    None
}

pub(crate) fn warn_if_skipped(doc: &Pandoc, context: &mut Context) {
    if context.compat_mode().is_native()
        && doc.blocks.is_empty()
        && context.log().iter().any(|entry| {
            matches!(entry, weavon::LogMessage::SkippedContent(text, _)
                    if !(text.starts_with("<!--") && text.ends_with("-->")))
        })
    {
        context.emit_diagnostic(weavon::Diagnostic::warning(
            EMPTY_EXTRACTION,
            "The reader skipped content and recovered no document body.",
        ));
    }
}

pub(crate) fn warn_if_empty(doc: &Pandoc, context: &mut Context) {
    if context.compat_mode().is_native()
        && !weavon::shared::stringify_blocks(&doc.blocks)
            .trim()
            .is_empty()
    {
        context.emit_diagnostic(weavon::Diagnostic::warning(
            EMPTY_EXTRACTION,
            "The document contains text but the writer produced no output.",
        ));
    }
}

#[cfg(test)]
pub(crate) fn incomplete(diagnostics: &[weavon::Diagnostic]) -> bool {
    ExtractionCoverage::from_diagnostics(diagnostics).has_missing()
}

/// Reads a document from bytes. `name` is the file name, or empty for
/// standard input.
#[cold]
#[inline(never)]
pub(super) fn load_bytes(
    bytes: &[u8],
    name: &str,
    options: &LoadOptions<'_>,
    context: &mut Context,
) -> Result<Loaded> {
    if options.from.is_none() && weavon::parts::is_ods_file(name) {
        return load_ods(bytes, context);
    }
    let mode = CompatMode::Native;
    let mut sniffed = None;
    let spec = match options.from {
        Some(spec) => spec.to_owned(),
        None => match formats::native_extension_format(name) {
            Some(format) => format.to_owned(),
            None => {
                let found = formats::native_content_format(name, bytes)?;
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
    reader_options.password = options.password.clone();
    reader_options.preserve_yaml_types = options.preserve_yaml_types;
    let mut text = None;
    let mut doc = match reader {
        Reader::Binary(reader) => reader.read(bytes, &reader_options, context)?,
        Reader::Text(reader) => {
            let content = decode(name, bytes, context)?;
            let sources = Sources(vec![Source {
                name: name.into_text(),
                text: content.as_str().into_text(),
            }]);
            text = Some(content);
            if context.source_map().is_empty() {
                *context.source_map_mut() = SourceMap::from_sources(&sources);
            }
            if options.main_content && format == FormatId::Html {
                formats::read_html_main_content(&sources, &reader_options, context)?
            } else {
                reader.read(&sources, &reader_options, context)?
            }
        }
    };
    warn_if_skipped(&doc, context);
    if reader_options.extensions.contains(Extension::XInclude) {
        let include = IncludeOptions {
            source_file: (!name.is_empty()).then(|| name.to_owned()),
            reader_options: reader_options.clone(),
            ..IncludeOptions::default()
        };
        expand_includes(&mut doc, &include, context)
            .map_err(|error| include_error(error, context))?;
    }
    let read_blocks = (!context.span_table().is_empty()).then(|| doc.blocks.clone());
    if reader_options.extensions.contains(Extension::XCrossref) {
        let crossref = CrossrefOptions {
            chapters: chapters_from_meta(&doc.meta),
            ..CrossrefOptions::default()
        };
        resolve_crossrefs(&mut doc, &crossref, context)?;
    }
    if options.clean {
        clean_ast_for_llm(&mut doc, options.base_url);
    } else if let Some(base) = options.base_url {
        resolve_relative_urls(&mut doc, base);
    }
    if let Some(read_blocks) = read_blocks {
        context.span_table_mut().follow(&read_blocks, &doc.blocks);
    }
    Ok(Loaded {
        doc,
        format: format.into_string(),
        sniffed,
        extensions: reader_options.extensions,
        text,
    })
}

#[cold]
#[inline(never)]
fn include_error(error: Error, context: &mut Context) -> BoxError {
    let note = match context.host().is_sandboxed() {
        true => cold!("\n  = help: --sandbox reads no included file"),
        false => "",
    };
    match (&error, context.diagnostics().last()) {
        (Error::App(text), Some(diagnostic)) if *text == diagnostic.message => {
            let one = std::slice::from_ref(diagnostic);
            let text = weavon::render_human(one, context.source_map(), false);
            crate::app_err(&weavon_data::concat2(text.trim_end(), note))
        }
        _ => error.into(),
    }
}

/// Reads each sheet of an ODS file as a heading and a table.
#[cold]
#[inline(never)]
fn load_ods(bytes: &[u8], context: &Context) -> Result<Loaded> {
    let mut empty_left = context.limits.max_table_cells;
    let mut doc = Pandoc::default();
    for sheet in weavon::parts::sheets::read("ods", bytes, context)? {
        context.check_deadline()?;
        doc.blocks.extend(sheet.blocks(&mut empty_left)?);
    }
    Ok(Loaded {
        doc,
        format: "ods".to_owned(),
        sniffed: None,
        extensions: ReaderOptions::default().extensions,
        text: None,
    })
}

pub(super) fn write_regular_output(path: Option<&str>, bytes: &[u8], needs: &str) -> Result<()> {
    let Some(path) = path.filter(|path| *path != "-") else {
        return crate::write_output(bytes);
    };
    let mut outputs = StagedOutputs::default();
    outputs.stage(path, bytes, needs)?;
    outputs.commit()
}

pub(super) fn write_new_output(path: &str, bytes: &[u8]) -> Result<()> {
    let mut outputs = StagedOutputs::default();
    outputs.stage(path, bytes, "-o takes")?;
    outputs.files[0].publish_new()
}

#[derive(Default)]
pub(super) struct StagedOutputs {
    files: Vec<StagedFile>,
    folders: NewFolders,
}

impl StagedOutputs {
    #[cold]
    #[inline(never)]
    pub(super) fn stage(&mut self, path: &str, bytes: &[u8], needs: &str) -> Result<()> {
        use std::io::Write as _;

        let permissions = check_output_file(path, needs)?;
        let target = Path::new(path);
        if let Some(parent) = target.parent() {
            self.folders.create(parent)?;
        }
        let failed = |error: std::io::Error| crate::io_error(path, "withFile", &error);
        let (staged, mut file) =
            StagedFile::create(TEMPORARY, target, permissions).map_err(failed)?;
        self.files.push(staged);
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(failed)
    }

    pub(super) fn commit(self) -> Result<()> {
        for mut staged in self.files.into_iter().rev() {
            staged.publish()?;
        }
        Ok(())
    }
}

#[cold]
#[inline(never)]
pub(super) fn check_output_file(path: &str, needs: &str) -> Result<Option<std::fs::Permissions>> {
    let target = Path::new(path);
    let last = path
        .rsplit(std::path::is_separator)
        .next()
        .unwrap_or_default();
    if matches!(last, "" | "." | "..") || target.file_name().is_none() {
        return Err(staged::not_a_file(target, needs));
    }
    if let Some((folder, metadata)) = first_non_folder(target.parent())? {
        return Err(if metadata.is_symlink() {
            staged::is_a_link(&folder, needs)
        } else {
            opt_err!(
                "{} a new file or a regular file, but {} is not a folder.",
                display: needs,
                folder.display()
            )
        });
    }
    staged::replaced_permissions(target, needs)
}

/// A link directly below the root, as `/tmp` on macOS, belongs to the
/// system and counts as a folder.
#[cold]
#[inline(never)]
pub(super) fn first_non_folder(
    folder: Option<&std::path::Path>,
) -> Result<Option<(std::path::PathBuf, std::fs::Metadata)>> {
    let mut walked = std::path::PathBuf::new();
    let mut components = folder.into_iter().flat_map(std::path::Path::components);
    while let Some(component) = components.next() {
        let below_root = cfg!(unix) && walked.has_root() && walked.parent().is_none();
        walked.push(component);
        if !matches!(component, std::path::Component::Normal(_)) {
            continue;
        }
        match std::fs::symlink_metadata(&walked) {
            Ok(metadata) if metadata.is_dir() || metadata.is_symlink() && below_root => {}
            Ok(metadata) => return Ok(Some((walked, metadata))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if components.any(|later| later == std::path::Component::ParentDir) {
                    return Err(opt_err!(
                        "{} does not exist. Give a path without '..' after a missing folder.",
                        display: walked.display()
                    ));
                }
                return Ok(None);
            }
            Err(error) => {
                return Err(crate::io_error(
                    &walked.to_string_lossy(),
                    "createDirectory",
                    &error,
                ));
            }
        }
    }
    Ok(None)
}

/// Writes a line to standard error. A failed write does not stop the
/// subcommand.
pub(super) fn note(text: &str) {
    let _ = crate::stderr::text(&weavon::ast::join_text!(text, "\n"));
}

pub(super) fn note_diagnostics(context: &Context) {
    note_diagnostics_from(context, 0);
}

/// Writes the diagnostics after the first `start` ones.
#[cold]
#[inline(never)]
pub(super) fn note_diagnostics_from(context: &Context, start: usize) {
    let diagnostics: Vec<_> = context
        .diagnostics()
        .get(start..)
        .unwrap_or_default()
        .iter()
        .filter(|d| d.code != OMITTED_BY_OPTION)
        .cloned()
        .collect();
    if !diagnostics.is_empty() {
        note(
            weavon::render_human(&diagnostics, context.source_map(), false)
                .as_str()
                .trim_end(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_path_with_a_link_stays_closed() {
        use std::os::fd::AsFd as _;
        use std::os::unix::fs::symlink;

        let folder = std::env::temp_dir().join(format!("weavon-beneath-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("project/notes")).unwrap();
        let project = folder.join("project");
        std::fs::write(folder.join("secret.md"), "secret").unwrap();
        std::fs::write(project.join("notes/a.md"), "text").unwrap();
        symlink("../secret.md", project.join("file.md")).unwrap();
        symlink("..", project.join("linked")).unwrap();
        let root = std::fs::File::open(&project).unwrap();
        let read = |path: &str| {
            let file = open_beneath(root.as_fd(), std::path::Path::new(path));
            file.map(|file| read_regular(file, 100).unwrap())
        };
        assert_eq!(read("notes/a.md").unwrap(), b"text");
        for path in ["file.md", "linked/secret.md", ""] {
            assert!(read(path).is_err(), "{path}");
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_native_context_refuses_private_and_metadata_addresses() {
        if crate::native::offline_from_env() {
            return;
        }
        let mut context = native_context();
        for url in [
            "http://169.254.169.254/latest/meta-data/",
            "http://127.0.0.1:9/",
        ] {
            let request = weavon::FetchRequest::new(url, &[]);
            let error = context.host().fetch(&request).unwrap_err();
            assert!(
                error.to_string().contains("not a public address"),
                "{error}"
            );
        }
    }

    #[test]
    fn extraction_coverage_tracks_pages_sections_and_omissions() {
        let diags = vec![
            weavon::Diagnostic::warning(
                weavon_pdf::SCANNED_PAGE_DIAGNOSTIC_CODE,
                "Page 3 has images and no text, so it is possibly a scanned image.",
            ),
            weavon::Diagnostic::warning(
                weavon_pdf::PAGE_TRUNCATED_DIAGNOSTIC_CODE,
                "page 1: the page has more content than the limit",
            ),
            weavon::Diagnostic::warning(
                LATEX_CONTENT_SKIPPED,
                "Skipped substantive LaTeX content in \\custom at line 4, column 1.",
            ),
            weavon::Diagnostic::info(
                OMITTED_BY_OPTION,
                "Slide 2 speaker notes were omitted by default.",
            ),
        ];
        let coverage = ExtractionCoverage::from_diagnostics(&diags);
        assert_eq!(coverage.missing_pages, vec![1, 3]);
        assert_eq!(coverage.missing_sections.len(), 1);
        assert_eq!(coverage.intentional_omissions.len(), 1);
        assert!(coverage.has_missing());
        assert!(incomplete(&diags));
        assert_eq!(coverage.completeness_str(false, false), "missing_content");
    }
}
