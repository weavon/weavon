use crate::Result;
use crate::lists::CollectVec as _;
use weavon::shared::IntoText;
mod sandbox_host;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Component, Path, is_separator};

use weavon::ast::{Inline, MetaValue, Pandoc};
use weavon::error::io_error;
use weavon::options::Abbreviations;
use weavon::{CompatMode, Context, Error, LocalResource, LogMessage};

use super::input::{decode_owned, utf8_decoding_error};
use super::metadata::{data_abbreviations, data_metadata_file, stays_in_metadata_directory};
use super::{check_utf8, is_http_url, write_error};
use crate::cli::HIGHLIGHT_STYLES;
use crate::settings::{Filter, Settings, VarJson, VarValue};
pub use sandbox_host::SandboxHost;
pub(crate) use sandbox_host::{caller_font_files, read_outside_as_missing};

/// Checks a highlighting style name or a theme file, returning the loaded
/// theme bytes when `style` names a `.theme` file so writers reuse them
/// without re-reading (allowing single-read sources such as `/dev/stdin`).
#[cold]
#[inline(never)]
pub(super) fn load_highlight_theme(
    style: &str,
    read: impl FnOnce(&str) -> std::io::Result<Vec<u8>>,
) -> Result<Option<weavon::LoadedFile>> {
    if HIGHLIGHT_STYLES.contains(&style.to_ascii_lowercase().as_str()) {
        return Ok(None);
    }
    if !style.ends_with(".theme") {
        return Err(opt_err!("Unknown highlight-style {}", style));
    }
    let (bytes, _) = read_theme(style, read)?;
    Ok(Some(weavon::LoadedFile {
        path: style.into_text(),
        bytes: bytes.into(),
    }))
}

/// Checks a highlighting style name or a theme file.
pub fn check_highlight_style(
    style: &str,
    read: impl FnOnce(&str) -> std::io::Result<Vec<u8>>,
) -> weavon::Result<()> {
    load_highlight_theme(style, read)?;
    Ok(())
}

/// Reads and parses a theme file with the theme reader of the writers, so
/// that the check and the writers accept the same files.
fn read_theme(
    style: &str,
    read: impl FnOnce(&str) -> std::io::Result<Vec<u8>>,
) -> Result<(Vec<u8>, weavon_highlight::Style)> {
    let bytes = read(style).map_err(|error| io_error(style, "openBinaryFile", &error))?;
    let theme = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|text| weavon_highlight::Style::from_json(text).ok())
        .ok_or_else(|| opt_err!("Could not read highlighting theme {}", style))?;
    Ok((bytes, theme))
}

fn fetch_media_url(
    url: &str,
    max_bytes: u64,
    context: &mut Context,
) -> std::result::Result<(Vec<u8>, Option<String>), String> {
    context.report(LogMessage::Fetching(url.into_text()));
    let wire_url = url.split('#').next().unwrap_or(url);
    let mut headers = context.state.request_headers.clone();
    if !headers
        .iter()
        .any(|(name, _)| name.trim().eq_ignore_ascii_case("user-agent"))
        && !context.compat_mode().is_native()
    {
        headers.push((
            "User-Agent".into_text(),
            weavon::ast::join_text!("pandoc/", weavon::PANDOC_VERSION).into_text(),
        ));
    }
    let mut request = weavon::FetchRequest::new(wire_url, &headers);
    request.max_bytes = max_bytes;
    let response = context.host().fetch(&request).map_err(|err| match err {
        Error::Http { message, .. } => message.into_string(),
        other => other.to_string(),
    })?;
    if !response.is_success() {
        return Err(say!("HTTP status {}", display: response.status));
    }
    Ok((
        response.body,
        response.content_type.map(weavon::Text::into_string),
    ))
}

/// Extracts media into `dir` and rewrites matching `Image` URLs in `doc` to
/// match <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->'s `--extract-media` output.
///
/// Outside `--sandbox`, also fetches referenced local images (and `data:` URIs)
/// into `context.media` within `context.limits`, replacing missing local images
/// with Pandoc's placeholder `Span` and warning.
#[cold]
#[inline(never)]
pub(super) fn extract_media(
    dir: &str,
    doc: &mut Pandoc,
    settings: &Settings,
    staged: Option<&mut Vec<super::output::StagedMedia>>,
    context: &mut Context,
) -> Result<()> {
    let mut url_to_key: HashMap<String, String> = HashMap::new();
    let mut missing_urls: HashSet<String> = HashSet::new();

    // Step 1: Collect image URLs referenced in the document and populate
    // `context.media` for `data:` URIs and (outside `--sandbox`) local files.
    let mut doc_urls: Vec<String> = Vec::new();
    {
        struct UrlCollector<'a>(&'a mut Vec<String>);
        impl weavon::ast::walk::Visitor for UrlCollector<'_> {
            fn inline(&mut self, inline: &Inline) {
                if let Inline::Image(b) = inline {
                    let (_, _, target) = &**b;
                    self.0.push(target.url.to_string());
                }
            }
        }
        let mut collector = UrlCollector(&mut doc_urls);
        weavon::ast::walk::query(doc, &mut collector);
    }

    let max_total = context.limits.max_archive_size;
    let max_single = context.limits.max_resource_size;
    let mut fetched_total: u64 = context
        .media
        .iter()
        .map(|(_, item)| item.contents.len() as u64)
        .sum();
    let mut seen_urls: HashSet<String> = HashSet::new();

    for url in doc_urls {
        if !seen_urls.insert(url.clone()) {
            continue;
        }
        match fetch_media_for_url(
            url,
            settings,
            max_total,
            max_single,
            &mut fetched_total,
            context,
        ) {
            MediaFetch::Skipped => {}
            MediaFetch::Stored { url, key } => {
                url_to_key.insert(url, key);
            }
            MediaFetch::Missing(url) => {
                missing_urls.insert(url);
            }
        }
    }

    // Step 2: Write all entries in `context.media` safely confined under `dir`.
    let rewrites = write_media_entries(dir, url_to_key, settings, staged, context)?;

    // Step 3: Rewrite extracted image URLs and replace missing local images.
    rewrite_media_urls(doc, &rewrites, &missing_urls);
    Ok(())
}

/// What `--extract-media` did with one image URL of the document.
enum MediaFetch {
    /// The image keeps its URL and gets no new media entry.
    Skipped,
    /// The media of the URL is in `context.media` under `key`.
    Stored { url: String, key: String },
    /// The fetch failed, so the image gets a placeholder.
    Missing(String),
}

/// Puts the media of one image URL into `context.media` within the media
/// budget, and adds its size to `fetched_total`.
fn fetch_media_for_url(
    url: String,
    settings: &Settings,
    max_total: u64,
    max_single: u64,
    fetched_total: &mut u64,
    context: &mut Context,
) -> MediaFetch {
    let stripped = url.strip_prefix("./").unwrap_or(url.as_str());
    if context.media.get(&url).is_some() || context.media.get(stripped).is_some() {
        return MediaFetch::Skipped;
    }
    if settings.sandbox {
        return MediaFetch::Skipped;
    }
    if let Some((mime, bytes)) = weavon_archive::media::decode_data_uri(&url, max_single) {
        if fetched_total.saturating_add(bytes.len() as u64) <= max_total {
            *fetched_total = fetched_total.saturating_add(bytes.len() as u64);
            let digest = weavon_archive::media::sha1_hex(&bytes);
            let key = match extension_for_mime(&mime) {
                Some(ext) => weavon_data::concat3(&digest, ".", ext),
                None => digest,
            };
            context.media.insert(
                key.clone(),
                weavon::MediaItem {
                    mime_type: mime.into_text(),
                    contents: bytes,
                },
            );
            return MediaFetch::Stored { url, key };
        }
        return MediaFetch::Skipped;
    }
    let remaining = max_total.saturating_sub(*fetched_total).min(max_single);
    if super::is_http_url(&url) {
        return match fetch_media_url(&url, remaining, context) {
            Ok((bytes, response_mime)) => {
                *fetched_total = fetched_total.saturating_add(bytes.len() as u64);
                let path_part = url.split(['?', '#']).next().unwrap_or(&url);
                let (_, sniffed_mime) =
                    weavon_archive::media::image_size_and_mime(&bytes, Some(path_part));
                let mime = response_mime
                    .as_deref()
                    .and_then(|ct| ct.split(';').next())
                    .map(str::trim)
                    .filter(|ct| !ct.is_empty())
                    .or(sniffed_mime)
                    .unwrap_or("application/octet-stream");
                let digest = weavon_archive::media::sha1_hex(&bytes);
                let key = match extension_for_mime(mime) {
                    Some(ext) => weavon_data::concat3(&digest, ".", ext),
                    None => weavon_data::concat2(&digest, ".so"),
                };
                context.media.insert(
                    key.clone(),
                    weavon::MediaItem {
                        mime_type: mime.into_text(),
                        contents: bytes,
                    },
                );
                MediaFetch::Stored { url, key }
            }
            Err(detail) => {
                context.report(LogMessage::CouldNotFetchResource(
                    url.as_str().into_text(),
                    detail.into_text(),
                ));
                MediaFetch::Missing(url)
            }
        };
    }
    let remote_from_source = context
        .state
        .source_url
        .as_deref()
        .and_then(|base| weavon::resolve_redirect(base, &url))
        .filter(|resolved| super::is_http_url(resolved));
    if let Some(resolved) = remote_from_source {
        return match fetch_media_url(&resolved, remaining, context) {
            Ok((bytes, response_mime)) => {
                *fetched_total = fetched_total.saturating_add(bytes.len() as u64);
                let path = weavon::shared::percent_decode(&url);
                let (_, sniffed_mime) =
                    weavon_archive::media::image_size_and_mime(&bytes, Some(&path));
                let mime = response_mime
                    .as_deref()
                    .and_then(|ct| ct.split(';').next())
                    .map(str::trim)
                    .filter(|ct| !ct.is_empty())
                    .or(sniffed_mime)
                    .unwrap_or("application/octet-stream");
                let key = if weavon_archive::media::is_safe_media_path(stripped)
                    && !stripped.contains(['%', ' ', '[', ']'])
                {
                    stripped.to_owned()
                } else if let Some(ext) = extension_for_mime(mime) {
                    weavon_data::concat3(&(weavon_archive::media::sha1_hex(&bytes)), ".", ext)
                } else {
                    let key = weavon_archive::media::hashed_media_path(&path, &bytes);
                    if key.contains('.') {
                        key.into_string()
                    } else {
                        weavon_data::concat2(&key, ".so")
                    }
                };
                context.media.insert(
                    key.clone(),
                    weavon::MediaItem {
                        mime_type: mime.into_text(),
                        contents: bytes,
                    },
                );
                MediaFetch::Stored { url, key }
            }
            Err(detail) => {
                context.report(LogMessage::CouldNotFetchResource(
                    resolved.as_str().into_text(),
                    detail.into_text(),
                ));
                MediaFetch::Missing(url)
            }
        };
    }
    let mode = context.compat_mode();
    let classified = weavon::local_resource(&url, mode);
    let path = match &classified {
        weavon::LocalResource::Path(path) | weavon::LocalResource::FileUri { path, .. } => {
            path.as_str()
        }
        weavon::LocalResource::InvalidScheme => {
            context.report(LogMessage::CouldNotFetchResource(
                url.as_str().into_text(),
                say!(
                    "{}\nReplacing image with description.",
                    weavon::invalid_scheme_message(&url)
                )
                .into_text(),
            ));
            return MediaFetch::Missing(url);
        }
        weavon::LocalResource::InvalidFileUri => {
            context.report(LogMessage::CouldNotFetchResource(
                url.as_str().into_text(),
                "replacing image with description".into_text(),
            ));
            return MediaFetch::Missing(url);
        }
    };
    let limit = usize::try_from(remaining).unwrap_or(usize::MAX);
    let mut loaded: Option<Vec<u8>> = None;
    let mime_src = classified.mime_source(&url, mode);
    for candidate in resource_candidates(path, &settings.resource_path) {
        if let Ok(bytes) = context.host().read_file_limited(&candidate, limit) {
            loaded = Some(bytes);
            break;
        }
    }
    if let Some(bytes) = loaded {
        *fetched_total = fetched_total.saturating_add(bytes.len() as u64);
        let (_, mime) = weavon_archive::media::image_size_and_mime(&bytes, Some(mime_src));
        let key = if weavon_archive::media::is_safe_media_path(stripped)
            && !stripped.contains(['%', ' ', '[', ']'])
        {
            stripped.to_owned()
        } else if let Some(ext) =
            weavon_archive::media::mime_from_extension(mime_src).and_then(extension_for_mime)
        {
            weavon_data::concat3(&(weavon_archive::media::sha1_hex(&bytes)), ".", ext)
        } else {
            let key = weavon_archive::media::hashed_media_path(mime_src, &bytes);
            if key.contains('.') {
                key.into_string()
            } else {
                weavon_data::concat2(&key, ".so")
            }
        };
        context.media.insert(
            key.clone(),
            weavon::MediaItem {
                mime_type: mime.unwrap_or("application/octet-stream").into_text(),
                contents: bytes,
            },
        );
        MediaFetch::Stored { url, key }
    } else {
        context.report(LogMessage::CouldNotFetchResource(
            url.as_str().into_text(),
            "replacing image with description".into_text(),
        ));
        MediaFetch::Missing(url)
    }
}

/// Writes each entry of `context.media` under `dir` and returns the new
/// target of each media key and each image URL.
fn write_media_entries(
    dir: &str,
    url_to_key: HashMap<String, String>,
    settings: &Settings,
    mut staged: Option<&mut Vec<super::output::StagedMedia>>,
    context: &mut Context,
) -> Result<HashMap<String, String>> {
    let entries: Vec<(String, weavon::MediaItem)> = context
        .media
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect_vec();
    let clean_dir = dir.trim_end_matches(is_separator);
    let mut rewrites: HashMap<String, String> = HashMap::new();

    for (key, item) in entries {
        let safe_key = weavon_archive::media::sanitize_media_path(&key, &item.contents);
        let ast_target = if clean_dir.is_empty() {
            weavon_data::concat2("/", &safe_key)
        } else {
            weavon_data::concat3(clean_dir, "/", &safe_key)
        };
        let log_target = ast_target.strip_prefix("./").unwrap_or(ast_target.as_str());
        context.report(LogMessage::Extracting(log_target.into_text()));
        if staged.is_some() && context.media.get(&ast_target).is_none() {
            context.media.insert(ast_target.clone(), item.clone());
        }
        if let Some(staged) = staged.as_deref_mut() {
            super::output::write_media(Some(staged), dir, &safe_key, item.contents, context)
        } else {
            write_extracted_media(dir, &safe_key, &item.contents, settings, context)
        }
        .map_err(|err| write_error(&ast_target, "withBinaryFile", &err))?;
        rewrites.insert(key, ast_target.clone());
        rewrites.insert(safe_key.into_string(), ast_target);
    }

    for (orig_url, key) in url_to_key {
        if let Some(target) = rewrites.get(&key).cloned() {
            rewrites.insert(orig_url, target);
        }
    }
    Ok(rewrites)
}

fn write_extracted_media(
    dir: &str,
    rel_path: &str,
    contents: &[u8],
    settings: &Settings,
    context: &mut Context,
) -> std::io::Result<()> {
    crate::memory::child::record_output(&Path::new(dir).join(rel_path));
    match context.host().write_media_file(dir, rel_path, contents) {
        Ok(()) => Ok(()),
        Err(error)
            if error.kind() == std::io::ErrorKind::AlreadyExists
                && context.compat_mode().is_compat()
                && remove_replaceable_compat_media(dir, rel_path, settings, context) =>
        {
            context.host().write_media_file(dir, rel_path, contents)
        }
        Err(error) => Err(error),
    }
}

fn is_input_media_target(dir: &str, rel_path: &str, context: &Context) -> bool {
    let target = Path::new(dir).join(rel_path);
    let mode = context.compat_mode();
    context.state.input_files.iter().any(|input| {
        let raw = input.as_str();
        if raw == "-" || is_http_url(raw) {
            return false;
        }
        let path = super::input_path(raw, mode);
        super::same_file(Path::new(&*path), &target)
    })
}

fn remove_replaceable_compat_media(
    dir: &str,
    rel_path: &str,
    settings: &Settings,
    context: &mut Context,
) -> bool {
    if is_input_media_target(dir, rel_path, context) {
        return false;
    }
    let Ok(pinned) = weavon::PinnedRoot::new(Path::new(dir)) else {
        return false;
    };
    if settings.sandbox || context.host().is_sandboxed() {
        let Ok(base) =
            sandbox_host::sandbox_media_write_root(dir, settings.native.current_folder_only)
        else {
            return false;
        };
        if base == "." {
            let Ok(cwd) = std::env::current_dir().and_then(|path| path.canonicalize()) else {
                return false;
            };
            if !pinned.path().starts_with(&cwd) {
                return false;
            }
        }
    }
    let (parent_rel, filename) = match rel_path.rsplit_once('/') {
        Some((parent, name)) => (parent, name),
        None => ("", rel_path),
    };
    let folder_path = if parent_rel.is_empty() {
        pinned.path().to_path_buf()
    } else {
        pinned.path().join(parent_rel)
    };
    let Ok(folder) = pinned.open_folder(&folder_path) else {
        return false;
    };
    let Ok(file) = folder.open_file(filename.as_ref()) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if meta.nlink() != 1 {
            return false;
        }
    }
    drop(file);
    folder.remove_file(filename.as_ref()).is_ok()
}

/// Rewrites the URL of each extracted image and replaces each missing image
/// with a placeholder.
fn rewrite_media_urls(
    doc: &mut Pandoc,
    rewrites: &HashMap<String, String>,
    missing_urls: &HashSet<String>,
) {
    if !rewrites.is_empty() || !missing_urls.is_empty() {
        struct MediaRewriter<'a> {
            rewrites: &'a HashMap<String, String>,
            missing: &'a HashSet<String>,
        }
        impl weavon::ast::walk::VisitorMut for MediaRewriter<'_> {
            fn inline(&mut self, inline: &mut Inline) {
                if let Inline::Image(b) = inline {
                    let (_, alt, target) = &mut **b;
                    if let Some(new_url) = self.rewrites.get(target.url.as_str()).or_else(|| {
                        target
                            .url
                            .strip_prefix("./")
                            .and_then(|s| self.rewrites.get(s))
                    }) {
                        target.url = new_url.as_str().into_text();
                    } else if self.missing.contains(target.url.as_str()) {
                        let orig_src = std::mem::take(&mut target.url);
                        let orig_title = std::mem::take(&mut target.title);
                        let alt_inlines = std::mem::take(alt);
                        *inline = Inline::span(
                            weavon::ast::Attr::new(
                                "",
                                vec!["image".into_text(), "placeholder".into_text()],
                                vec![
                                    ("original-image-src".into_text(), orig_src),
                                    ("original-image-title".into_text(), orig_title),
                                ],
                            ),
                            alt_inlines,
                        );
                    }
                }
            }
        }
        let mut rewriter = MediaRewriter {
            rewrites,
            missing: missing_urls,
        };
        weavon::ast::walk::walk_mut(doc, &mut rewriter);
    }
}

fn extension_for_mime(mime: &str) -> Option<&'static str> {
    weavon::ast::match_name! { mime,
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/svg+xml" => Some("svg"),
        "image/webp" => Some("webp"),
        "image/bmp" => Some("bmp"),
        "image/tiff" => Some("tiff"),
        "image/x-icon" => Some("ico"),
        "application/pdf" => Some("pdf"),
        _ => None,
    }
}

/// Reads the EPUB metadata before the template and input files.
#[cold]
#[inline(never)]
pub(super) fn read_epub_metadata(path: &str, context: &mut Context) -> Result<String> {
    let bytes = context
        .host()
        .read_file(path)
        .map_err(|error| io_error(path, "withBinaryFile", &error))?;
    String::from_utf8(bytes)
        .map_err(|error| utf8_decoding_error(path, error.as_bytes(), error.utf8_error()))
}

fn sandbox_named_files(settings: &Settings) -> impl Iterator<Item = String> + '_ {
    let citation = |name: &String| {
        let mode = settings.native.mode;
        if mode.is_native() {
            citation_path(name, mode)
        } else {
            name.clone()
        }
    };
    settings
        .reference_doc
        .iter()
        .chain(&settings.epub_cover_image)
        .cloned()
        .chain(
            settings
                .csl
                .iter()
                .chain(&settings.citation_abbreviations)
                .map(citation),
        )
        .chain(settings.epub_fonts.iter().cloned())
        .chain(settings.bibliography.iter().map(citation))
}

pub(super) fn citation_path(name: &str, mode: CompatMode) -> String {
    match weavon::local_resource(name, mode) {
        LocalResource::Path(path) | LocalResource::FileUri { path, .. } => path,
        _ => name.to_owned(),
    }
}

/// Checks the named files that Pandoc reads only in sandbox mode, in read order.
#[cold]
#[inline(never)]
pub(super) fn read_sandbox_named_files(settings: &Settings, context: &mut Context) -> Result<()> {
    if !settings.sandbox {
        return Ok(());
    }
    for path in sandbox_named_files(settings) {
        if !matches!(
            context.host().path_kind(&path, true),
            Ok(weavon::PathKind::Directory)
        ) {
            context
                .host()
                .read_file(&path)
                .map_err(|error| io_error(&path, "withBinaryFile", &error))?;
        }
    }
    Ok(())
}

/// Reads and parses each `--syntax-definition` file in the order of Pandoc,
/// after the template. Pandoc does it for each output format, so a bad file
/// is an error also when the writer does not highlight. Each file is read
/// one time, so `/dev/stdin` and a pipe work; the writers get the bytes.
#[cold]
#[inline(never)]
pub(super) fn read_syntax_definitions(
    settings: &Settings,
    context: &mut Context,
) -> Result<Vec<weavon::LoadedFile>> {
    read_syntax_definition_paths(
        settings.syntax_definitions.iter().map(String::as_str),
        context,
    )
}

/// Reads and validates custom KDE XML syntax definition files from `paths`.
pub(crate) fn read_syntax_definition_paths<'a>(
    mut paths: impl ExactSizeIterator<Item = &'a str>,
    context: &mut Context,
) -> Result<Vec<weavon::LoadedFile>> {
    read_syntax_definition_files(&mut paths, context)
}

#[cold]
#[inline(never)]
fn read_syntax_definition_files(
    paths: &mut dyn ExactSizeIterator<Item = &str>,
    context: &mut Context,
) -> Result<Vec<weavon::LoadedFile>> {
    if paths.len() > weavon_highlight::MAX_DEFINITION_FILES {
        return Err(Error::SyntaxMap(
            weavon_data::wrap_u64(
                "more than ",
                weavon_highlight::MAX_DEFINITION_FILES as u64,
                " syntax definitions",
            )
            .into_text(),
        )
        .into());
    }
    let mut files = Vec::with_capacity(paths.len());
    let mut total_bytes: usize = 0;
    for path in paths {
        let remaining = weavon_highlight::MAX_TOTAL_DEFINITION_BYTES.saturating_sub(total_bytes);
        let limit = weavon_highlight::MAX_DEFINITION_BYTES.min(remaining);
        let bytes = context
            .host()
            .read_file_limited(path, limit)
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::FileTooLarge
                    && remaining < weavon_highlight::MAX_DEFINITION_BYTES
                {
                    Error::SyntaxMap(
                        weavon_data::wrap_u64(
                            "syntax definitions exceed ",
                            weavon_highlight::MAX_TOTAL_DEFINITION_BYTES as u64,
                            " bytes",
                        )
                        .into_text(),
                    )
                } else if cfg!(windows)
                    && context.host().path_kind(path, true).ok()
                        == Some(weavon::PathKind::Directory)
                {
                    io_error(
                        path,
                        "withBinaryFile",
                        &std::io::ErrorKind::IsADirectory.into(),
                    )
                } else {
                    io_error(path, "withBinaryFile", &error)
                }
            })?;
        total_bytes = total_bytes.saturating_add(bytes.len());
        // Pandoc decodes the file before it parses it, so a byte that is not
        // UTF-8 is an error also in a comment.
        if let Err(error) = std::str::from_utf8(&bytes) {
            let before = bytes.get(..error.valid_up_to()).unwrap_or_default();
            return Err(Error::SyntaxMap(invalid_utf8_message(before).into_text()).into());
        }
        files.push(weavon::LoadedFile {
            path: path.into_text(),
            bytes: bytes.into(),
        });
    }
    if !files.is_empty() {
        weavon_highlight::Registry::new()
            .add_definitions(files.iter().map(|file| (file.path.as_str(), &*file.bytes)))
            .map_err(|e| Error::SyntaxMap(e.into_text()))?;
    }
    Ok(files)
}

/// The message for the byte after `before`, which is not UTF-8. The column
/// counts no byte order mark and no carriage return.
fn invalid_utf8_message(before: &[u8]) -> String {
    let text = String::from_utf8_lossy(before);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let last_line = text.rsplit('\n').next().unwrap_or_default();
    let line = text.matches('\n').count() + 1;
    let column = last_line.chars().filter(|c| *c != '\r').count() + 1;
    say!("{}:{}: invalid UTF-8 byte sequence", display: line, column)
}

pub(crate) fn doc_has_classified_code(doc: &Pandoc) -> bool {
    struct HasCode(bool);
    impl weavon::ast::walk::Visitor for HasCode {
        fn block(&mut self, block: &weavon::ast::Block) {
            if let weavon::ast::Block::CodeBlock(b) = block
                && !b.0.classes.is_empty()
            {
                self.0 = true;
            }
        }

        fn inline(&mut self, inline: &Inline) {
            if let Inline::Code(b) = inline
                && !b.0.classes.is_empty()
            {
                self.0 = true;
            }
        }
    }
    let mut visitor = HasCode(false);
    weavon::ast::walk::query(doc, &mut visitor);
    visitor.0
}

pub(super) fn drop_unused_syntax_definitions(
    doc: &Pandoc,
    writer: &super::OutputWriter,
    embedded_pdf: bool,
    writer_options: &mut weavon::WriterOptions,
) {
    let highlights = writer_options.highlight_style.is_some()
        || (embedded_pdf
            && !matches!(
                writer_options.highlight_method,
                weavon::HighlightMethod::None
            ));
    if !writer_options.syntax_definitions.is_empty()
        && matches!(writer, super::OutputWriter::Builtin(_))
        && (!highlights || !doc_has_classified_code(doc))
    {
        writer_options.syntax_definitions.clear();
    }
}

/// The JSON form of a built-in highlighting style or of a theme file, as
/// `--print-highlight-style` prints it.
pub fn print_highlight_style(
    style: &str,
    read: impl FnOnce(&str) -> std::io::Result<Vec<u8>>,
) -> weavon::Result<Vec<u8>> {
    if let Some(builtin) = weavon_highlight::Style::builtin(style) {
        return Ok(builtin.to_json().into_bytes());
    }
    if !style.ends_with(".theme") {
        return Err(opt_err!("Unknown highlight-style {}", style).into());
    }
    let (_, theme) = read_theme(style, read)?;
    Ok(theme.to_json().into_bytes())
}

/// Reads the custom abbreviations, one per line. Uses the default list if
/// the user has no custom file.
#[cold]
#[inline(never)]
pub(super) fn abbreviations(
    settings: &Settings,
    data_dir: &str,
    context: &mut Context,
) -> Result<Abbreviations> {
    let (name, bytes) = match &settings.abbreviations {
        Some(path) => {
            let bytes = context
                .host()
                .read_file(path)
                .map_err(|error| io_error(path, "withBinaryFile", &error))?;
            (path.as_str(), bytes)
        }
        // Pandoc reads the file `abbreviations` of the user data folder or
        // `PANDOC_DATA_DIRS`, also under `--sandbox`; its UTF-8 error names the empty name.
        None => {
            let extra: Vec<String> = context
                .state
                .data_dirs
                .iter()
                .map(|d| d.as_str().to_owned())
                .collect_vec();
            let mut found = None;
            for dir in std::iter::once(data_dir).chain(extra.iter().map(String::as_str)) {
                if let Ok(bytes) = context.host().read_file(&data_abbreviations(dir)) {
                    found = Some(bytes);
                    break;
                }
            }
            match found {
                Some(bytes) => ("", bytes),
                None => return Ok(Abbreviations::default()),
            }
        }
    };
    check_utf8(name, &bytes)?;
    let text = decode_owned(name, bytes, context)?;
    Ok(text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(Into::into)
        .collect())
}

/// Joins the user data folder and a path in it, as the Haskell `</>` does:
/// an empty folder gives the path alone, and a folder that ends with `/`
/// gets no second separator.
pub fn data_path(data_dir: &str, rest: &str) -> String {
    if data_dir.is_empty() || data_dir.ends_with(is_separator) {
        weavon_data::concat2(data_dir, rest)
    } else {
        weavon_data::concat3(data_dir, "/", rest)
    }
}

/// The file `name` in the subfolder `folder` of the user data folder. An
/// absolute `name` stays as it is, as with the Haskell `</>`: the data
/// folder never gives a different file for an absolute name.
pub fn data_file(data_dir: &str, folder: &str, name: &str) -> String {
    if keeps_own_root(name) {
        name.to_owned()
    } else {
        data_path(data_dir, &weavon_data::concat3(folder, "/", name))
    }
}

/// Joins a resource folder and a name as Pandoc does. A folder that is empty
/// or ends with `/` gets no separator. Then one `./` at the start goes, with
/// each `/` that follows it. No other part changes: `r1//` and `./inc.txt`
/// give `r1//./inc.txt`, and `.` and `./inc.txt` give `./inc.txt`.
fn join_resource(dir: &str, name: &str) -> String {
    let joined = if dir.is_empty() || dir.ends_with(is_separator) {
        weavon_data::concat2(dir, name)
    } else {
        weavon_data::concat3(dir, "/", name)
    };
    match joined.strip_prefix("./") {
        Some(rest) => rest.trim_start_matches('/').to_owned(),
        None => joined,
    }
}

/// Returns `true` when the Haskell `</>` keeps `name` and drops the folder:
/// a name with a root (`/a`, and `\a` or `C:\a` on Windows), or a name
/// with a drive (`C:a` on Windows).
fn keeps_own_root(name: &str) -> bool {
    let path = Path::new(name);
    path.has_root() || matches!(path.components().next(), Some(Component::Prefix(_)))
}

/// The files that Pandoc tries for a resource NAME, in order: NAME in each
/// folder of the resource path. An absolute NAME is only itself. The resource
/// path always ends with the working folder (`Settings::add_resource_path`).
pub fn resource_candidates(name: &str, resource_path: &VecDeque<String>) -> Vec<String> {
    if keeps_own_root(name) {
        return vec![name.to_owned()];
    }
    resource_path
        .iter()
        .map(|dir| join_resource(dir, name))
        .collect_vec()
}

/// Returns the first candidate of NAME that is a regular file.
pub(super) fn find_resource(
    name: &str,
    settings: &Settings,
    context: &mut Context,
) -> Option<String> {
    resource_candidates(name, &settings.resource_path)
        .into_iter()
        .find(|candidate| context.host().file_exists(candidate))
}

/// The local file name that an option value gives: the decoded path of a
/// `file:` URI, else the value. In compat mode each `%XX` escape of a plain
/// name is decoded too, and another URI scheme is an error, as in Pandoc.
pub(crate) fn resource_name(value: &str, mode: CompatMode) -> weavon::Result<String> {
    match weavon::local_resource(value, mode) {
        LocalResource::FileUri { path, .. } => Ok(path),
        LocalResource::Path(path) if mode.is_compat() => Ok(path),
        LocalResource::InvalidScheme if mode.is_compat() => Err(Error::Http {
            url: value.into_text(),
            message: weavon::invalid_scheme_message(value).into_text(),
        }),
        _ => Ok(value.to_owned()),
    }
}

/// Reads an include file as Pandoc does: an absolute name directly, a
/// relative name at the first of its resource candidates that is a regular
/// file. Each read is reported as a loaded resource.
#[cold]
#[inline(never)]
pub(super) fn read_include(
    path: &str,
    settings: &Settings,
    context: &mut Context,
) -> Result<Vec<u8>> {
    let path = &resource_name(path, context.compat_mode())?;
    let found = if Path::new(path).has_root() {
        path.to_owned()
    } else {
        find_resource(path, settings, context)
            .ok_or_else(|| Error::ResourceNotFound(path.as_str().into_text()))?
    };
    let bytes = context
        .host()
        .read_file(&found)
        .map_err(|error| io_error(&found, "withBinaryFile", &error))?;
    context.report(LogMessage::LoadedResource(
        path.as_str().into_text(),
        found.into_text(),
    ));
    Ok(bytes)
}

/// Reads a caller-specified PDF file strictly as a regular non-symlink file,
/// bounded by `max_bytes`.
///
/// Rejects symlinks, directories, FIFOs, sockets, devices, and oversized files
/// both with and without `--sandbox`. Only explicit CLI paths are ever passed
/// here — document YAML frontmatter can never supply paths.
pub(super) fn read_pdf_file(path: &str, max_bytes: usize, flag_label: &str) -> Result<Vec<u8>> {
    #[cfg(unix)]
    let mut file = {
        use nix::fcntl::OFlag;
        use std::os::unix::fs::OpenOptionsExt as _;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags((OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK).bits())
            .open(path)
            .map_err(|err| {
                if err.raw_os_error() == Some(nix::errno::Errno::ELOOP as i32) {
                    pdf_err!(
                        "{}: symbolic links are not permitted for {}",
                        path,
                        flag_label
                    )
                } else {
                    pdf_err!("{}: cannot open PDF file for {}: {}", display: path, flag_label, err)
                }
            })?
    };

    #[cfg(not(unix))]
    let mut file = {
        let lmeta = std::fs::symlink_metadata(path).map_err(
            |err| pdf_err!("{}: cannot stat PDF file for {}: {}", display: path, flag_label, err),
        )?;
        if lmeta.file_type().is_symlink() {
            return Err(pdf_err!(
                "{}: symbolic links are not permitted for {}",
                path,
                flag_label
            ));
        }
        std::fs::File::open(path).map_err(
            |err| pdf_err!("{}: cannot open PDF file for {}: {}", display: path, flag_label, err),
        )?
    };

    let meta = file.metadata().map_err(|err| {
        pdf_err!(
            "{}: cannot inspect PDF file for {}: {}",
            display: path,
            flag_label,
            err
        )
    })?;
    if meta.is_dir() {
        return Err(pdf_err!(
            "{}: directories are not permitted for {}",
            path,
            flag_label
        ));
    }
    if !meta.is_file() {
        return Err(pdf_err!(
            "{}: only regular files are permitted for {}",
            path,
            flag_label
        ));
    }
    if meta.len() > max_bytes as u64 {
        return Err(pdf_err!(
            "{}: PDF file exceeds the {}-byte limit for {}",
            display: path,
            max_bytes,
            flag_label
        ));
    }

    let limit = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let mut bytes = Vec::new();
    crate::read_at_most(&mut file, limit, &mut bytes).map_err(
        |err| pdf_err!("{}: cannot read PDF file for {}: {}", display: path, flag_label, err),
    )?;
    if bytes.len() > max_bytes {
        return Err(pdf_err!(
            "{}: PDF file exceeds the {}-byte limit for {}",
            display: path,
            max_bytes,
            flag_label
        ));
    }
    Ok(bytes)
}

/// Reads a caller-specified `--pdf-prepend` / `--pdf-append` file strictly as a
/// regular non-symlink file, bounded by `max_bytes`.
pub(super) fn read_pdf_attachment(path: &str, max_bytes: usize) -> Result<Vec<u8>> {
    read_pdf_file(path, max_bytes, "--pdf-prepend/--pdf-append")
}
