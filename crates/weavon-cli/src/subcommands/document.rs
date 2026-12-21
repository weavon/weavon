//! Reading one document for a subcommand, in native mode.
//!
//! The input format is `-f`, else the file extension, else the result of
//! content sniffing. The native steps of the conversion run after the
//! reader: `x_include`, `x_crossref`, and the clean tree of `--clean`.

use weavon::ast::Pandoc;
use weavon::crossref::{CrossrefOptions, chapters_from_meta, resolve_crossrefs};
use weavon::include::{IncludeOptions, expand_includes};
use weavon::rag::{clean_ast_for_llm, resolve_relative_urls};
use weavon::shared::IntoText;
use weavon::{
    CompatMode, Context, Error, Extension, Extensions, FormatId, FormatSpec, Reader, ReaderOptions,
    Result, SniffedFormat, Source, SourceMap, Sources, formats,
};

use crate::convert::decode;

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

/// Returns `true` for standard input: no path or `-`.
pub(super) fn is_stdin(path: Option<&str>) -> bool {
    path.is_none_or(|path| path == "-")
}

pub(super) fn refuse_output_over_input(input: &str, output: Option<&str>) -> Result<()> {
    if output.is_some_and(|path| {
        input != "-" && path != "-" && crate::convert::same_file(input.as_ref(), path.as_ref())
    }) {
        return Err(crate::opt_err("The output would replace the input."));
    }
    Ok(())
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
    let loaded = load_bytes(&bytes, name, options, context)?;
    if !options.quiet {
        note_diagnostics(context);
    }
    Ok(loaded)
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
    let read_blocks = (!context.span_table().is_empty()).then(|| doc.blocks.clone());
    if reader_options.extensions.contains(Extension::XInclude) {
        let include = IncludeOptions {
            source_file: (!name.is_empty()).then(|| name.to_owned()),
            reader_options: reader_options.clone(),
            ..IncludeOptions::default()
        };
        expand_includes(&mut doc, &include, context)?;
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

pub(super) fn write_regular_output(path: Option<&str>, bytes: &[u8], needs: &str) -> Result<()> {
    use std::io::Write as _;

    let Some(path) = path.filter(|path| *path != "-") else {
        return crate::write_stdout(bytes);
    };
    let permissions = check_output_file(path, needs)?;
    let target = std::path::Path::new(path);
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|error| {
            weavon::error::io_error(&parent.to_string_lossy(), "createDirectory", &error)
        })?;
    }
    let temporary = temp_path(target).map_err(|error| Error::Io(error.to_string().into_text()))?;
    let written = create_output(&temporary, permissions)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&temporary, target));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written.map_err(|error| weavon::error::io_error(path, "withFile", &error))
}

/// Makes a new file. A file that replaces one with `replaced` permissions
/// starts private, so no other user opens it before it takes them.
pub(super) fn create_output(
    path: &std::path::Path,
    replaced: Option<std::fs::Permissions>,
) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if replaced.is_some() {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    if let Some(permissions) = replaced {
        file.set_permissions(permissions)?;
    }
    Ok(file)
}

pub(super) fn temp_path(
    dest: &std::path::Path,
) -> std::result::Result<std::path::PathBuf, getrandom::Error> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce)?;
    Ok(dest.with_file_name(format!(".weavon-{:032x}.tmp", u128::from_ne_bytes(nonce))))
}

pub(super) fn check_output_file(path: &str, needs: &str) -> Result<Option<std::fs::Permissions>> {
    let not_a_file = || {
        crate::opt_err_fmt(format_args!(
            "{needs} a new file or a regular file, not '{path}'."
        ))
    };
    let target = std::path::Path::new(path);
    let last = path
        .rsplit(std::path::is_separator)
        .next()
        .unwrap_or_default();
    if matches!(last, "" | "." | "..") || target.file_name().is_none() {
        return Err(not_a_file());
    }
    let link = |place: &std::path::Path| {
        crate::opt_err_fmt(format_args!(
            "{needs} a new file or a regular file, but {} is a symbolic link.",
            place.display()
        ))
    };
    if let Some((folder, metadata)) = first_non_folder(target.parent())?
        && metadata.is_symlink()
    {
        return Err(link(&folder));
    }
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_symlink() => Err(link(target)),
        Ok(metadata) if !metadata.is_file() => Err(not_a_file()),
        Ok(metadata) if metadata.permissions().readonly() => {
            let denied = std::io::ErrorKind::PermissionDenied.into();
            Err(weavon::error::io_error(path, "withFile", &denied))
        }
        Ok(metadata) => Ok(Some(metadata.permissions())),
        Err(_) => Ok(None),
    }
}

/// A link directly below the root, as `/tmp` on macOS, belongs to the
/// system and counts as a folder. A `..` after a missing folder is an
/// error, because the folders made for the output decide where it leads.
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
                    return Err(crate::opt_err_fmt(format_args!(
                        "{} does not exist. Give a path without '..' after a missing folder.",
                        walked.display()
                    )));
                }
                return Ok(None);
            }
            Err(error) => {
                return Err(weavon::error::io_error(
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
pub(super) fn note_diagnostics_from(context: &Context, start: usize) {
    let diagnostics = context.diagnostics().get(start..).unwrap_or_default();
    if !diagnostics.is_empty() {
        note(
            weavon::render_human(diagnostics, context.source_map(), false)
                .as_str()
                .trim_end(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
