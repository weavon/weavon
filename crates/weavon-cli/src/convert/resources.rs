use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Component, Path, is_separator};

use weavon::ast::{Inline, MetaValue, Pandoc};
use weavon::error::io_error;
use weavon::options::Abbreviations;
use weavon::{Context, Error, LogMessage, Result};

use super::input::{decode_owned, utf8_decoding_error};
use super::metadata::{data_abbreviations, data_metadata_file, stays_in_metadata_directory};
use super::{check_utf8, write_error};
use crate::cli::HIGHLIGHT_STYLES;
use crate::settings::{Filter, Settings, VarJson, VarValue};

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
        return Err(crate::opt_err_fmt(format_args!(
            "Unknown highlight-style {style}"
        )));
    }
    let (bytes, _) = read_theme(style, read)?;
    Ok(Some(weavon::LoadedFile {
        path: style.into(),
        bytes: bytes.into(),
    }))
}

/// Checks a highlighting style name or a theme file.
pub fn check_highlight_style(
    style: &str,
    read: impl FnOnce(&str) -> std::io::Result<Vec<u8>>,
) -> Result<()> {
    load_highlight_theme(style, read).map(|_| ())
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
        .ok_or_else(|| {
            crate::opt_err_fmt(format_args!("Could not read highlighting theme {style}"))
        })?;
    Ok((bytes, theme))
}

fn fetch_media_url(
    url: &str,
    max_bytes: u64,
    context: &mut Context,
) -> std::result::Result<(Vec<u8>, Option<String>), String> {
    context.report(LogMessage::Fetching(url.into()));
    let wire_url = url.split('#').next().unwrap_or(url);
    let mut headers = context.state.request_headers.clone();
    if !headers
        .iter()
        .any(|(name, _)| name.trim().eq_ignore_ascii_case("user-agent"))
        && !context.compat_mode().is_native()
    {
        headers.push((
            "User-Agent".into(),
            format!("pandoc/{}", weavon::PANDOC_VERSION).into(),
        ));
    }
    let mut request = weavon::FetchRequest::new(wire_url, &headers);
    request.max_bytes = max_bytes;
    let response = context.host().fetch(&request).map_err(|err| match err {
        Error::Http { message, .. } => message.into_string(),
        other => other.to_string(),
    })?;
    if !response.is_success() {
        return Err(format!("HTTP status {}", response.status));
    }
    Ok((
        response.body,
        response.content_type.map(weavon::Text::into_string),
    ))
}

/// Extracts media into `dir` and rewrites matching `Image` URLs in `doc` to
/// match <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->'s `--extract-media` output.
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
        let stripped = url.strip_prefix("./").unwrap_or(url.as_str());
        if context.media.get(&url).is_some() || context.media.get(stripped).is_some() {
            continue;
        }
        if settings.sandbox {
            continue;
        }
        if let Some((mime, bytes)) = weavon_archive::media::decode_data_uri(&url, max_single) {
            if fetched_total.saturating_add(bytes.len() as u64) <= max_total {
                fetched_total = fetched_total.saturating_add(bytes.len() as u64);
                let digest = weavon_archive::media::sha1_hex(&bytes);
                let key = match extension_for_mime(&mime) {
                    Some(ext) => weavon_data::concat3(&digest, ".", ext),
                    None => digest,
                };
                context.media.insert(
                    key.clone(),
                    weavon::MediaItem {
                        mime_type: mime.into(),
                        contents: bytes,
                    },
                );
                url_to_key.insert(url, key);
            }
            continue;
        }
        let remaining = max_total.saturating_sub(fetched_total).min(max_single);
        if super::is_http_url(&url) {
            match fetch_media_url(&url, remaining, context) {
                Ok((bytes, response_mime)) => {
                    fetched_total = fetched_total.saturating_add(bytes.len() as u64);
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
                            mime_type: mime.into(),
                            contents: bytes,
                        },
                    );
                    url_to_key.insert(url, key);
                }
                Err(detail) => {
                    context.report(LogMessage::CouldNotFetchResource(
                        url.as_str().into(),
                        detail.into(),
                    ));
                    missing_urls.insert(url);
                }
            }
            continue;
        }
        if has_uri_scheme(&url) {
            continue;
        }
        let remote_from_source = context
            .state
            .source_url
            .as_deref()
            .and_then(|base| weavon::resolve_redirect(base, &url))
            .filter(|resolved| super::is_http_url(resolved));
        if let Some(resolved) = remote_from_source {
            match fetch_media_url(&resolved, remaining, context) {
                Ok((bytes, response_mime)) => {
                    fetched_total = fetched_total.saturating_add(bytes.len() as u64);
                    let path = percent_decode(&url);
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
                            mime_type: mime.into(),
                            contents: bytes,
                        },
                    );
                    url_to_key.insert(url, key);
                }
                Err(detail) => {
                    context.report(LogMessage::CouldNotFetchResource(
                        resolved.as_str().into(),
                        detail.into(),
                    ));
                    missing_urls.insert(url);
                }
            }
            continue;
        }
        let limit = usize::try_from(remaining).unwrap_or(usize::MAX);
        let mut loaded: Option<Vec<u8>> = None;
        let path = percent_decode(&url);
        for candidate in resource_candidates(&path, &settings.resource_path) {
            if let Ok(bytes) = context.host().read_file_limited(&candidate, limit) {
                loaded = Some(bytes);
                break;
            }
        }
        if let Some(bytes) = loaded {
            fetched_total = fetched_total.saturating_add(bytes.len() as u64);
            let (_, mime) = weavon_archive::media::image_size_and_mime(&bytes, Some(&path));
            let key = if weavon_archive::media::is_safe_media_path(stripped)
                && !stripped.contains(['%', ' ', '[', ']'])
            {
                stripped.to_owned()
            } else if let Some(ext) =
                weavon_archive::media::mime_from_extension(&path).and_then(extension_for_mime)
            {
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
                    mime_type: mime.unwrap_or("application/octet-stream").into(),
                    contents: bytes,
                },
            );
            url_to_key.insert(url, key);
        } else {
            context.report(LogMessage::CouldNotFetchResource(
                url.as_str().into(),
                "replacing image with description".into(),
            ));
            missing_urls.insert(url);
        }
    }

    // Step 2: Write all entries in `context.media` safely confined under `dir`.
    let entries: Vec<(String, Vec<u8>)> = context
        .media
        .iter()
        .map(|(k, v)| (k.to_string(), v.contents.clone()))
        .collect();
    let clean_dir = dir.trim_end_matches(is_separator);
    let mut rewrites: HashMap<String, String> = HashMap::new();

    for (key, bytes) in entries {
        let safe_key = weavon_archive::media::sanitize_media_path(&key, &bytes);
        let ast_target = if clean_dir.is_empty() {
            weavon_data::concat2("/", &safe_key)
        } else {
            weavon_data::concat3(clean_dir, "/", &safe_key)
        };
        let log_target = ast_target.strip_prefix("./").unwrap_or(ast_target.as_str());
        context.report(LogMessage::Extracting(log_target.into()));
        context
            .host()
            .write_media_file(dir, &safe_key, &bytes)
            .map_err(|err| write_error(&ast_target, "withBinaryFile", &err))?;
        rewrites.insert(key, ast_target.clone());
        rewrites.insert(safe_key.into_string(), ast_target);
    }

    for (orig_url, key) in url_to_key {
        if let Some(target) = rewrites.get(&key).cloned() {
            rewrites.insert(orig_url, target);
        }
    }

    // Step 3: Rewrite extracted image URLs and replace missing local images.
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
                        target.url = new_url.as_str().into();
                    } else if self.missing.contains(target.url.as_str()) {
                        let orig_src = std::mem::take(&mut target.url);
                        let orig_title = std::mem::take(&mut target.title);
                        let alt_inlines = std::mem::take(alt);
                        *inline = Inline::span(
                            weavon::ast::Attr::new(
                                "",
                                vec!["image".into(), "placeholder".into()],
                                vec![
                                    ("original-image-src".into(), orig_src),
                                    ("original-image-title".into(), orig_title),
                                ],
                            ),
                            alt_inlines,
                        );
                    }
                }
            }
        }
        let mut rewriter = MediaRewriter {
            rewrites: &rewrites,
            missing: &missing_urls,
        };
        weavon::ast::walk::walk_mut(doc, &mut rewriter);
    }
    Ok(())
}

fn has_uri_scheme(url: &str) -> bool {
    let Some((scheme, _)) = url.split_once(':') else {
        return false;
    };
    scheme.len() >= 2
        && scheme.as_bytes()[0].is_ascii_alphabetic()
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

pub(super) fn percent_decode(url: &str) -> String {
    let bytes = weavon_archive::media::decode_percent_bytes(url, url.len()).unwrap_or_default();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn extension_for_mime(mime: &str) -> Option<&'static str> {
    match mime {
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

/// Selects the file names for one sandbox option.
type SandboxNamedFiles = fn(&Settings) -> Vec<&String>;

const SANDBOX_NAMED_FILES: &[SandboxNamedFiles] = &[
    |s| s.reference_doc.iter().collect(),
    |s| s.csl.iter().collect(),
    |s| s.citation_abbreviations.iter().collect(),
    |s| s.epub_fonts.iter().collect(),
    |s| s.bibliography.iter().collect(),
];

/// Checks the named files that Pandoc reads only in sandbox mode, in read order.
#[cold]
#[inline(never)]
pub(super) fn read_sandbox_named_files(settings: &Settings, context: &mut Context) -> Result<()> {
    if !settings.sandbox {
        return Ok(());
    }
    for named in SANDBOX_NAMED_FILES {
        for path in named(settings) {
            if !matches!(
                context.host().path_kind(path, true),
                Ok(weavon::PathKind::Directory)
            ) {
                context
                    .host()
                    .read_file(path)
                    .map_err(|error| io_error(path, "withBinaryFile", &error))?;
            }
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
#[cold]
#[inline(never)]
pub(crate) fn read_syntax_definition_paths<'a>(
    paths: impl ExactSizeIterator<Item = &'a str>,
    context: &mut Context,
) -> Result<Vec<weavon::LoadedFile>> {
    if paths.len() > weavon_highlight::MAX_DEFINITION_FILES {
        return Err(Error::SyntaxMap(
            weavon_data::wrap_u64(
                "more than ",
                weavon_highlight::MAX_DEFINITION_FILES as u64,
                " syntax definitions",
            )
            .into(),
        ));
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
                        .into(),
                    )
                } else if cfg!(windows)
                    && context.host().path_kind(path, true).ok()
                        == Some(weavon::PathKind::Directory)
                {
                    io_error(
                        path,
                        "openBinaryFile",
                        &std::io::ErrorKind::IsADirectory.into(),
                    )
                } else {
                    io_error(path, "openBinaryFile", &error)
                }
            })?;
        total_bytes = total_bytes.saturating_add(bytes.len());
        // Pandoc decodes the file before it parses it: a byte that is not
        // UTF-8, also in a comment, stops the run with exit code 1.
        if let Err(error) = std::str::from_utf8(&bytes) {
            return Err(Error::Io(
                weavon_highlight::utf8_message(&bytes, &error).into(),
            ));
        }
        files.push(weavon::LoadedFile {
            path: path.into(),
            bytes: bytes.into(),
        });
    }
    if !files.is_empty() {
        weavon_highlight::Registry::new()
            .add_definitions(files.iter().map(|file| (file.path.as_str(), &*file.bytes)))
            .map_err(|e| Error::SyntaxMap(e.into()))?;
    }
    Ok(files)
}

/// The JSON form of a built-in highlighting style or of a theme file, as
/// `--print-highlight-style` prints it.
pub fn print_highlight_style(
    style: &str,
    read: impl FnOnce(&str) -> std::io::Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    if let Some(builtin) = weavon_highlight::Style::builtin(style) {
        return Ok(builtin.to_json().into_bytes());
    }
    if !style.ends_with(".theme") {
        return Err(crate::opt_err_fmt(format_args!(
            "Unknown highlight-style {style}"
        )));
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
                .collect();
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

/// The host of `--sandbox`: it reads only the local files and command-line
/// input URLs that the command line or a defaults file names, and only when
/// the conversion needs them. Secondary remote resources (images, CSS,
/// includes) and all other system access are blocked, and permitted input URLs
/// still pass through the same network address guard as non-sandbox runs.
///
/// The font files of the embedded PDF engine are permitted only when the
/// caller names them: a `-V` or `-M` value (or a `variables` or `metadata`
/// key of a defaults file) of `mainfont`, `monofont`, `CJKmainfont` or
/// `pdf-font`, and the font packs of the user data folder. Metadata in the
/// document itself never permits a file. Only the font loader reads these
/// files ([`weavon::Host::read_font`]): an image or an include that names
/// one stays blocked.
#[derive(Debug, Default)]
pub struct SandboxHost {
    permitted: HashSet<String>,
    /// Permitted command-line input HTTP(S) URLs (with `#fragment` stripped).
    permitted_urls: HashSet<String>,
    /// Guarded network host used only for permitted command-line input URLs.
    inner: weavon::ConfiguredNativeHost,
    /// The font files that the caller names. Only regular files read.
    fonts: HashSet<String>,
    /// The font packs of the user data folder. A pack reads only when it is
    /// a regular file in the font pack folder after all links.
    font_packs: HashSet<String>,
    extract_media: Option<String>,
}

/// Returns the font files that the caller names for the embedded PDF engine:
/// the `-V` and `-M` values of [`weavon_pdf::EMBEDDED_FONT_FIELDS`] (also
/// from a defaults file) that name font files. The document metadata is not
/// in `settings`, so it never adds a file.
fn caller_font_files(settings: &Settings) -> HashSet<String> {
    fn json_texts(value: &VarJson, out: &mut Vec<String>) {
        match value {
            VarJson::String(text) => out.push(text.clone()),
            VarJson::Array(items) => items.iter().for_each(|item| json_texts(item, out)),
            _ => {}
        }
    }
    let is_font_field = |name: &str| weavon_pdf::EMBEDDED_FONT_FIELDS.contains(&name);
    let mut values = Vec::new();
    for (name, value) in &settings.variables {
        if is_font_field(name) {
            match value {
                VarValue::Text(text) => values.push(text.clone()),
                VarValue::Json(json) => json_texts(json, &mut values),
            }
        }
    }
    for (name, value) in &settings.metadata {
        if is_font_field(name) {
            match value {
                MetaValue::MetaList(items) => {
                    values.extend(items.iter().map(weavon_pdf::embedded_font_meta_text));
                }
                MetaValue::MetaBool(_) => {}
                other => values.push(weavon_pdf::embedded_font_meta_text(other)),
            }
        }
    }
    values
        .iter()
        .filter_map(|value| weavon_pdf::embedded_font_path(value))
        .collect()
}

/// Reads the font pack `path` when it is a regular file in its folder (the
/// font pack folder) after all links are resolved. A link in the font pack
/// folder to a file in another folder gives "not found".
fn read_font_pack(path: &str, max_bytes: usize) -> std::io::Result<Vec<u8>> {
    let folder = Path::new(path)
        .parent()
        .ok_or(std::io::ErrorKind::NotFound)?
        .canonicalize()?;
    let file = Path::new(path).canonicalize()?;
    if !file.starts_with(&folder) {
        return Err(std::io::ErrorKind::NotFound.into());
    }
    let file = file.to_str().ok_or(std::io::ErrorKind::NotFound)?;
    weavon::Host::read_regular_file(&mut weavon::NativeHost, file, Some(max_bytes))
}

impl SandboxHost {
    /// Returns a host that permits the files that the settings name: each
    /// named file and a highlighting theme file. Templates are read past
    /// this host (`TemplateFiles`).
    pub fn new(settings: &Settings, inputs: &[String], data_dir: &str) -> Self {
        let mut permitted: HashSet<String> = inputs
            .iter()
            .chain(&settings.metadata_files)
            .chain(&settings.css)
            .chain(&settings.bibliography)
            .chain(&settings.syntax_definitions)
            .chain(&settings.epub_fonts)
            .chain(settings.abbreviations.iter())
            .chain(settings.reference_doc.iter())
            .chain(settings.epub_metadata.iter())
            .chain(settings.epub_cover_image.iter())
            .chain(settings.csl.iter())
            .chain(settings.citation_abbreviations.iter())
            .chain(&settings.citation_abbreviations_options)
            .cloned()
            .collect();
        for include in settings
            .include_in_header
            .iter()
            .chain(&settings.include_before_body)
            .chain(&settings.include_after_body)
        {
            permitted.extend(resource_candidates(include, &settings.resource_path));
        }
        if settings.syntax_highlighting.ends_with(".theme") {
            permitted.insert(settings.syntax_highlighting.clone());
        }
        // The sandbox does not limit the search of the user data folder or PANDOC_DATA_DIRS.
        let extra_data_dirs = crate::pandoc_data_dirs();
        for dir in std::iter::once(data_dir).chain(extra_data_dirs.iter().map(String::as_str)) {
            permitted.extend(
                settings
                    .metadata_files
                    .iter()
                    .filter(|path| stays_in_metadata_directory(path))
                    .map(|path| data_metadata_file(path, dir)),
            );
            permitted.insert(data_abbreviations(dir));
        }
        // `--resolve-citations` names the citation lockfile: `lockfile`
        // mode reads it with no network access.
        if settings.native.mode.is_native()
            && settings.native.resolve_citations
                != weavon::citations_lock::ResolveCitationsMode::Off
        {
            permitted.insert(
                settings
                    .native
                    .citations_lockfile
                    .clone()
                    .unwrap_or_else(|| weavon::citations_lock::DEFAULT_LOCKFILE.to_owned()),
            );
        }
        // `--sandbox` does not limit filters: each place of the filter search is permitted.
        let path_variable = std::env::var("PATH").unwrap_or_default();
        for filter in &settings.filters {
            if let Filter::Json(path) = filter {
                permitted.extend(crate::filter::candidates_with_extra(
                    path,
                    data_dir,
                    &extra_data_dirs,
                    &path_variable,
                ));
            }
        }
        let permitted_urls: HashSet<String> = inputs
            .iter()
            .filter(|input| super::is_http_url(input))
            .map(|url| url.split('#').next().unwrap_or(url).to_owned())
            .collect();
        SandboxHost {
            permitted,
            permitted_urls,
            inner: crate::native_host(settings, inputs),
            fonts: caller_font_files(settings),
            font_packs: weavon_pdf::embedded_font_pack_paths(data_dir)
                .into_iter()
                .collect(),
            extract_media: settings.extract_media.clone(),
        }
    }

    fn check_read(&self, path: &str) -> std::io::Result<()> {
        if !self.permitted.contains(path) {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        if cfg!(windows) && Path::new(path).is_dir() {
            return Err(std::io::ErrorKind::IsADirectory.into());
        }
        Ok(())
    }
}

impl weavon::Host for SandboxHost {
    fn is_sandboxed(&self) -> bool {
        true
    }

    /// Reads a named file of each kind, also `/dev/stdin` or a pipe, as Pandoc does.
    fn read_file(&mut self, path: &str) -> std::io::Result<Vec<u8>> {
        self.check_read(path)?;
        std::fs::read(path)
    }

    fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> std::io::Result<Vec<u8>> {
        self.check_read(path)?;
        weavon::read_real_file_limited(path, max_bytes)
    }

    /// Reads a permitted file strictly as a regular non-symlink file, bounded
    /// by `max_bytes`, so symlinks and FIFOs cannot escape or block `--sandbox`.
    fn read_regular_file(
        &mut self,
        path: &str,
        max_bytes: Option<usize>,
    ) -> std::io::Result<Vec<u8>> {
        self.check_read(path)?;
        read_regular_file_nofollow(path, max_bytes)
    }

    /// Reads a font file that the caller names, or a font pack of the user
    /// data folder. Only regular files read, so a device or a pipe never
    /// opens.
    fn read_font(&mut self, path: &str, max_bytes: usize) -> std::io::Result<Vec<u8>> {
        if self.fonts.contains(path) {
            weavon::Host::read_regular_file(&mut weavon::NativeHost, path, Some(max_bytes))
        } else if self.font_packs.contains(path) {
            read_font_pack(path, max_bytes)
        } else {
            Err(std::io::ErrorKind::NotFound.into())
        }
    }

    /// Only a named regular file exists, so a check never blocks on a device.
    fn file_exists(&mut self, path: &str) -> bool {
        self.permitted.contains(path) && Path::new(path).is_file()
    }

    /// Gives the kind of a named file only.
    fn path_kind(&mut self, path: &str, follow_links: bool) -> std::io::Result<weavon::PathKind> {
        if !self.permitted.contains(path) {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        weavon::Host::path_kind(&mut weavon::NativeHost, path, follow_links)
    }

    /// Confined write path for `--extract-media` under `--sandbox`: writes only
    /// inside the user-specified `--extract-media` directory without following symlinks,
    /// while keeping all other filesystem writes and arbitrary reads disabled.
    fn write_media_file(
        &mut self,
        root_dir: &str,
        rel_path: &str,
        contents: &[u8],
    ) -> std::io::Result<()> {
        if self.extract_media.as_deref() == Some(root_dir) {
            weavon::write_real_media_file(root_dir, rel_path, contents)
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                weavon_data::concat2(
                    root_dir,
                    ": media extraction path is not permitted in sandbox",
                ),
            ))
        }
    }

    fn fetch(&mut self, request: &weavon::FetchRequest<'_>) -> Result<weavon::FetchResponse> {
        if self.permitted_urls.contains(request.url) {
            weavon::Host::fetch(&mut self.inner, request)
        } else {
            Err(Error::Http {
                url: request.url.into(),
                message: "network access is not available in sandbox mode".into(),
            })
        }
    }

    /// Shows warnings and info messages on standard error, as without `--sandbox`.
    fn show_log_message(&mut self, message: &LogMessage) {
        weavon::Host::show_log_message(&mut weavon::NativeHost, message);
    }

    fn show_process_stderr(&mut self, bytes: &[u8]) {
        weavon::Host::show_process_stderr(&mut weavon::NativeHost, bytes);
    }

    /// Gives the filter search and the filter runner their variables, as
    /// without `--sandbox`: Pandoc runs filters outside the sandbox. The
    /// readers and writers see no environment (oracle: `SOURCE_DATE_EPOCH`
    /// gives no `pdf-trailer-id`, and `\today` is 1970-01-01).
    fn environment_variable(&mut self, name: &str) -> Option<weavon::Text> {
        if crate::filter::ENVIRONMENT_VARIABLES.contains(&name) {
            weavon::Host::environment_variable(&mut weavon::NativeHost, name)
        } else {
            None
        }
    }

    /// Gives the working directory to the variable `curdir`: Pandoc fills it
    /// also with `--sandbox`.
    fn working_directory(&mut self) -> std::io::Result<weavon::Text> {
        weavon::Host::working_directory(&mut weavon::NativeHost)
    }

    /// Sets a variable of the environment of a filter.
    fn set_environment_variable(&mut self, name: &str, value: Option<&str>) -> std::io::Result<()> {
        weavon::Host::set_environment_variable(&mut weavon::NativeHost, name, value)
    }

    /// Runs a filter: Pandoc runs filters also with `--sandbox`.
    fn run_process(
        &mut self,
        program: &str,
        arguments: &[weavon::Text],
        input: &[u8],
    ) -> std::io::Result<weavon::ProcessOutput> {
        weavon::Host::run_process(&mut weavon::NativeHost, program, arguments, input)
    }

    /// Runs a filter with a working directory, an environment, or output
    /// limits, under the same rule as `run_process`.
    fn run_process_with(
        &mut self,
        request: &weavon::ProcessRequest<'_>,
    ) -> std::io::Result<weavon::ProcessOutput> {
        weavon::Host::run_process_with(&mut weavon::NativeHost, request)
    }

    /// Runs a filter with a deadline and cancellation token, under the same
    /// rule as `run_process`.
    fn run_process_until(
        &mut self,
        request: &weavon::ProcessRequest<'_>,
        deadline: Option<std::time::Instant>,
        cancel: Option<&weavon::CancelToken>,
    ) -> std::io::Result<weavon::ProcessOutput> {
        weavon::Host::run_process_until(&mut weavon::NativeHost, request, deadline, cancel)
    }
}

/// Reads `path` strictly as a regular non-symlink file (`O_NOFOLLOW | O_NONBLOCK`
/// on Unix), bounded by `max_bytes` when given.
fn read_regular_file_nofollow(path: &str, max_bytes: Option<usize>) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;

    #[cfg(unix)]
    let mut file = {
        use nix::fcntl::OFlag;
        use std::os::unix::fs::OpenOptionsExt as _;

        let open_nb = || {
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags((OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC).bits())
                .open(path)
        };
        #[cfg(target_os = "macos")]
        let opened = {
            let mut opened = open_nb();
            if matches!(&opened, Err(err) if err.raw_os_error() == Some(93)) {
                // Keep O_NONBLOCK on retry so a FIFO swapped in before open can never block.
                for _ in 0..2 {
                    opened = open_nb();
                    if !matches!(&opened, Err(err) if err.raw_os_error() == Some(93)) {
                        break;
                    }
                }
            }
            opened
        };
        #[cfg(not(target_os = "macos"))]
        let opened = open_nb();
        match opened {
            Ok(file) => file,
            Err(err) if err.raw_os_error() == Some(nix::errno::Errno::ELOOP as i32) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    weavon_data::concat2(path, ": symbolic links are not permitted"),
                ));
            }
            Err(err) => return Err(err),
        }
    };

    #[cfg(not(unix))]
    let mut file = {
        let lmeta = std::fs::symlink_metadata(path)?;
        if lmeta.file_type().is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                weavon_data::concat2(path, ": symbolic links are not permitted"),
            ));
        }
        if lmeta.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::IsADirectory,
                weavon_data::concat2(path, ": is a directory"),
            ));
        }
        if !lmeta.file_type().is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                weavon_data::concat2(path, ": not a regular file"),
            ));
        }
        std::fs::File::open(path)?
    };

    let meta = file.metadata()?;
    if meta.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::IsADirectory,
            weavon_data::concat2(path, ": is a directory"),
        ));
    }
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            weavon_data::concat2(path, ": not a regular file"),
        ));
    }
    let mut bytes = Vec::new();
    match max_bytes {
        Some(max) => {
            if meta.len() > max as u64 {
                let mut msg = weavon_data::concat2(path, ": file is larger than ");
                weavon_data::push_usize(&mut msg, max);
                msg.push_str(" bytes");
                return Err(std::io::Error::new(std::io::ErrorKind::FileTooLarge, msg));
            }
            let limit = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
            file.take(limit).read_to_end(&mut bytes)?;
            if bytes.len() > max {
                let mut msg = weavon_data::concat2(path, ": file is larger than ");
                weavon_data::push_usize(&mut msg, max);
                msg.push_str(" bytes");
                return Err(std::io::Error::new(std::io::ErrorKind::FileTooLarge, msg));
            }
        }
        None => {
            file.read_to_end(&mut bytes)?;
        }
    }
    Ok(bytes)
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
        .collect()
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
    let found = if Path::new(path).has_root() {
        path.to_owned()
    } else {
        find_resource(path, settings, context)
            .ok_or_else(|| Error::ResourceNotFound(path.into()))?
    };
    let bytes = context
        .host()
        .read_file(&found)
        .map_err(|error| io_error(&found, "withBinaryFile", &error))?;
    context.report(LogMessage::LoadedResource(path.into(), found.into()));
    Ok(bytes)
}

/// Reads a caller-specified PDF file strictly as a regular non-symlink file,
/// bounded by `max_bytes`.
///
/// Rejects symlinks, directories, FIFOs, sockets, devices, and oversized files
/// both with and without `--sandbox`. Only explicit CLI paths are ever passed
/// here — document YAML frontmatter can never supply paths.
pub(super) fn read_pdf_file(path: &str, max_bytes: usize, flag_label: &str) -> Result<Vec<u8>> {
    use std::io::Read as _;

    #[cfg(unix)]
    let file = {
        use nix::fcntl::OFlag;
        use std::os::unix::fs::OpenOptionsExt as _;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags((OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK).bits())
            .open(path)
            .map_err(|err| {
                if err.raw_os_error() == Some(nix::errno::Errno::ELOOP as i32) {
                    crate::pdf_err_fmt(format_args!(
                        "{path}: symbolic links are not permitted for {flag_label}"
                    ))
                } else {
                    crate::pdf_err_fmt(format_args!(
                        "{path}: cannot open PDF file for {flag_label}: {err}"
                    ))
                }
            })?
    };

    #[cfg(not(unix))]
    let file = {
        let lmeta = std::fs::symlink_metadata(path).map_err(|err| {
            crate::pdf_err_fmt(format_args!(
                "{path}: cannot stat PDF file for {flag_label}: {err}"
            ))
        })?;
        if lmeta.file_type().is_symlink() {
            return Err(crate::pdf_err_fmt(format_args!(
                "{path}: symbolic links are not permitted for {flag_label}"
            )));
        }
        std::fs::File::open(path).map_err(|err| {
            crate::pdf_err_fmt(format_args!(
                "{path}: cannot open PDF file for {flag_label}: {err}"
            ))
        })?
    };

    let meta = file.metadata().map_err(|err| {
        crate::pdf_err_fmt(format_args!(
            "{path}: cannot inspect PDF file for {flag_label}: {err}"
        ))
    })?;
    if meta.is_dir() {
        return Err(crate::pdf_err_fmt(format_args!(
            "{path}: directories are not permitted for {flag_label}"
        )));
    }
    if !meta.is_file() {
        return Err(crate::pdf_err_fmt(format_args!(
            "{path}: only regular files are permitted for {flag_label}"
        )));
    }
    if meta.len() > max_bytes as u64 {
        return Err(crate::pdf_err_fmt(format_args!(
            "{path}: PDF file exceeds the {max_bytes}-byte limit for {flag_label}"
        )));
    }

    let limit = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes).map_err(|err| {
        crate::pdf_err_fmt(format_args!(
            "{path}: cannot read PDF file for {flag_label}: {err}"
        ))
    })?;
    if bytes.len() > max_bytes {
        return Err(crate::pdf_err_fmt(format_args!(
            "{path}: PDF file exceeds the {max_bytes}-byte limit for {flag_label}"
        )));
    }
    Ok(bytes)
}

/// Reads a caller-specified `--pdf-prepend` / `--pdf-append` file strictly as a
/// regular non-symlink file, bounded by `max_bytes`.
pub(super) fn read_pdf_attachment(path: &str, max_bytes: usize) -> Result<Vec<u8>> {
    read_pdf_file(path, max_bytes, "--pdf-prepend/--pdf-append")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::read_regular_file_nofollow;

    #[test]
    fn read_regular_file_nofollow_blocks_dir_symlink_and_fifo() {
        let base =
            std::env::temp_dir().join(format!("weavon-resources-nofollow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        let file = base.join("ok.txt");
        std::fs::write(&file, b"hello").unwrap();
        let data = read_regular_file_nofollow(file.to_str().unwrap(), Some(16)).unwrap();
        assert_eq!(data, b"hello");

        let too_big = read_regular_file_nofollow(file.to_str().unwrap(), Some(3));
        assert!(too_big.is_err());

        let dir_err = read_regular_file_nofollow(base.to_str().unwrap(), Some(16));
        assert!(dir_err.is_err());

        #[cfg(unix)]
        {
            let link = base.join("link.txt");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            let sym_err = read_regular_file_nofollow(link.to_str().unwrap(), Some(16)).unwrap_err();
            assert_eq!(sym_err.kind(), std::io::ErrorKind::PermissionDenied);

            let fifo = base.join("pipe.txt");
            nix::unistd::mkfifo(
                &fifo,
                nix::sys::stat::Mode::S_IRUSR | nix::sys::stat::Mode::S_IWUSR,
            )
            .unwrap();
            let fifo_err =
                read_regular_file_nofollow(fifo.to_str().unwrap(), Some(16)).unwrap_err();
            assert_eq!(fifo_err.kind(), std::io::ErrorKind::PermissionDenied);
        }

        let _ = std::fs::remove_dir_all(&base);
    }
}
