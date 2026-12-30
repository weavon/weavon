use std::collections::HashMap;
use std::io::ErrorKind;

use crate::CrateResult as Result;
use weavon_archive::gather::Gather as _;
use weavon_archive::media::{
    OCTET_STREAM, decode_data_uri, extension_for_mime, image_size_and_mime, mime_from_extension,
};
use weavon_archive::mime;
use weavon_core::error::io_error;
use weavon_core::{CompatMode, Context, Error, LogMessage};
use weavon_templates::Val;

use crate::path;

pub(super) struct Resource {
    pub id: String,
    pub href: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

impl Resource {
    /// Tells whether a reading system can fail to show the file. EPUB needs
    /// another file for it then.
    pub(super) fn needs_fallback(&self) -> bool {
        let mime = self.mime.split(';').next().unwrap_or_default().trim();
        !weavon_ast::is_name!(
            mime,
            "image/png" | "image/jpeg" | "image/gif" | "image/svg+xml" | "image/webp" | "text/css"
        ) && !["audio/", "video/", "font/"]
            .iter()
            .any(|kind| mime.starts_with(kind))
    }
}

/// The picture that a reading system shows in place of a file of a type that
/// it does not know.
pub(super) const FALLBACK: &str = "media/fallback.svg";
pub(super) const FALLBACK_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 40 30\"><path d=\"M1 1h38v28H1zl38 28m0-28L1 29\" fill=\"none\" stroke=\"#777\"/></svg>\n";

pub(super) struct Resources {
    pub media: Vec<Resource>,
    mapped: HashMap<String, String>,
    remaining: u64,
    mode: CompatMode,
}

impl Resources {
    pub(super) fn new(limit: u64, mode: CompatMode) -> Self {
        Self {
            media: Vec::new(),
            mapped: HashMap::new(),
            remaining: limit,
            mode,
        }
    }

    pub(super) fn embed(&mut self, source: &str, context: &mut Context) -> Result<String> {
        let url = self.package(source, context)?;
        Ok(if url.is_empty() {
            weavon_data::concat2("../", source)
        } else {
            url
        })
    }

    pub(super) fn is_missing(&self, url: &str) -> bool {
        url.strip_prefix("../")
            .and_then(|source| self.mapped.get(source))
            .is_some_and(String::is_empty)
    }

    /// Moves a file into the package and returns its path from a page. The
    /// path is empty when the file is missing.
    pub(super) fn package(&mut self, source: &str, context: &mut Context) -> Result<String> {
        if let Some(value) = self.mapped.get(source) {
            return Ok(value.clone());
        }
        let mut url = String::new();
        match fetch(source, context) {
            Ok(fetched) => {
                self.add_media(source, fetched)?;
                if let Some(file) = self.media.last() {
                    url = weavon_data::concat2("../", &file.href);
                }
            }
            Err(error) => context.report(match *error.0 {
                Error::Http { url, message } => LogMessage::http_error(source, &url, &message),
                Error::ResourceNotFound(path) => LogMessage::resource_not_found(source, &path),
                _ => return Err(error),
            }),
        }
        self.mapped.insert(source.into(), url.clone());
        Ok(url)
    }

    pub(super) fn add_media(&mut self, source: &str, fetched: Fetched) -> Result<()> {
        self.charge(fetched.contents.len())?;
        // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> names the file from the type alone, for example
        // `file0.so` for `application/octet-stream`, and from the source
        // when the fetch found no type.
        let extension = match &fetched.mime {
            Some(mime) if self.mode.is_native() => extension_for_mime(mime),
            Some(mime) => mime::preferred_extension(mime),
            None => None,
        }
        .or_else(|| {
            let (_, ext) = path::basename(source).rsplit_once('.')?;
            ext.bytes()
                .all(|c| c.is_ascii_alphanumeric())
                .then_some(ext)
        });
        let n = self.media.len();
        let (id, href) = match extension {
            Some(ext) => (
                weavon_data::concat4("file", &weavon_data::usize_str(n), "_", ext),
                weavon_data::concat4("media/file", &weavon_data::usize_str(n), ".", ext),
            ),
            None => (
                weavon_data::prefix_u64("file", (n) as u64),
                weavon_data::prefix_u64("media/file", (n) as u64),
            ),
        };
        // Pandoc names only the types of images, audio, and video.
        let mime = fetched.mime.filter(|mime| {
            self.mode.is_native()
                || ["image/", "audio/", "video/"]
                    .iter()
                    .any(|kind| mime.starts_with(kind))
        });
        self.media.push(Resource {
            id,
            href,
            mime: mime.unwrap_or_else(|| OCTET_STREAM.to_owned()),
            bytes: fetched.contents,
        });
        Ok(())
    }

    pub(super) fn charge(&mut self, size: usize) -> Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(size as u64)
            .ok_or_else(|| crate::app_err("The EPUB exceeds the archive size limit."))?;
        Ok(())
    }
}

/// The bytes of a resource and the media type that the fetch found.
pub(super) struct Fetched {
    pub contents: Vec<u8>,
    pub mime: Option<String>,
}

pub(super) fn fetch(source: &str, context: &mut Context) -> Result<Fetched> {
    let limit = context.limits.max_resource_size;
    if let Some(item) = context.media.get(source) {
        check_size(source, item.contents.len(), limit)?;
        return Ok(Fetched {
            contents: item.contents.clone(),
            mime: Some(item.mime_type.to_string()),
        });
    }
    let mut mime_path: Option<String> = None;
    let (contents, mime) = if source.starts_with("data:")
        || context.compat_mode().is_native() && weavon_core::shared::is_data_uri(source)
    {
        let (mime, contents) = decode_data_uri(source, limit).ok_or_else(|| missing(source))?;
        (contents, Some(mime))
    } else if source.starts_with("http://")
        || source.starts_with("https://")
        || source.starts_with("//")
    {
        let url = if source.starts_with("//") {
            let scheme = if context
                .state
                .source_url
                .as_deref()
                .is_some_and(|base| base.starts_with("https://"))
            {
                "https"
            } else {
                "http"
            };
            weavon_data::concat3(scheme, ":", source)
        } else {
            source.into()
        };
        let headers = context.state.request_headers.clone();
        let (bytes, mime) = context.host().fetch_url(&url, &headers)?;
        (bytes, mime.map(|m| m.into_string()))
    } else if let Some(resolved) =
        weavon_core::resolve_resource_url(context.state.source_url.as_deref(), source)
    {
        let headers = context.state.request_headers.clone();
        let (bytes, mime) = context.host().fetch_url(&resolved, &headers)?;
        (bytes, mime.map(|m| m.into_string()))
    } else {
        let name = match weavon_core::local_resource(source, context.compat_mode()) {
            weavon_core::LocalResource::Path(name)
            | weavon_core::LocalResource::FileUri { path: name, .. } => name,
            weavon_core::LocalResource::InvalidFileUri => {
                return Err(missing(source));
            }
            weavon_core::LocalResource::InvalidScheme => {
                return Err(crate::BoxError::from(Error::Http {
                    url: weavon_core::shared::text_from(source),
                    message: weavon_core::shared::text_owned(weavon_core::invalid_scheme_message(
                        source,
                    )),
                }));
            }
        };
        let bytes = local(&name, context)?;
        mime_path = Some(name);
        (bytes, None)
    };
    check_size(source, contents.len(), limit)?;
    let declared = mime.map(|mime| mime.split(';').next().unwrap_or_default().trim().to_owned());
    let inferred = mime_path.as_deref().unwrap_or(source);
    let mime = if context.compat_mode().is_native() {
        declared
            .or_else(|| {
                image_size_and_mime(&contents, Some(inferred))
                    .1
                    .map(str::to_owned)
            })
            .or_else(|| mime_from_extension(inferred).map(str::to_owned))
            .or_else(|| Some(OCTET_STREAM.to_owned()))
    } else {
        // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> names the type of a local file from its extension.
        declared.or_else(|| {
            let clean = inferred.split(['?', '#']).next().unwrap_or(inferred);
            let (_, ext) = path::basename(clean).rsplit_once('.')?;
            mime::by_extension(ext).map(str::to_owned)
        })
    };
    Ok(Fetched { contents, mime })
}

#[cold]
fn missing(source: &str) -> crate::BoxError {
    Error::ResourceNotFound(weavon_core::shared::text_from(source)).into()
}

fn check_size(source: &str, size: usize, limit: u64) -> Result<()> {
    if size as u64 > limit {
        return Err(crate::BoxError::from(Error::App(
            weavon_core::shared::text_owned(weavon_data::concat3(
                "The resource '",
                source,
                "' exceeds the size limit.",
            )),
        )));
    }
    Ok(())
}

fn local(source: &str, context: &mut Context) -> Result<Vec<u8>> {
    let mut dirs = context.state.resource_path.clone();
    if source.starts_with('/') || dirs.is_empty() {
        dirs = vec![Default::default()];
    }
    first_file(&dirs, source, context)?.ok_or_else(|| missing(source))
}

fn first_file(
    dirs: &[weavon_ast::Text],
    source: &str,
    context: &mut Context,
) -> Result<Option<Vec<u8>>> {
    let limit = usize::try_from(context.limits.max_resource_size).unwrap_or(usize::MAX);
    for dir in dirs {
        let dir = if dir == "." { "" } else { dir };
        match context
            .host()
            .read_file_limited(&path::join(dir, source), limit)
        {
            Ok(bytes) => return Ok(Some(bytes)),
            Err(error) if error.kind() == ErrorKind::FileTooLarge => {
                return Err(super::app_error(&error));
            }
            Err(_) => {}
        }
    }
    Ok(None)
}

pub(super) fn value_text(value: &Val) -> Option<String> {
    match value {
        Val::Simple(doc) => Some(doc.render(None)),
        _ => None,
    }
}

pub(super) fn styles(
    css: Option<&Val>,
    fonts: &[weavon_ast::Text],
    resources: &mut Resources,
    context: &mut Context,
) -> Result<Vec<Resource>> {
    let paths = match css {
        Some(Val::List(items)) => items.as_slice(),
        Some(value) => std::slice::from_ref(value),
        None => &[],
    };
    let mut paths: Vec<String> = paths.iter().filter_map(value_text).gather();
    let defaults = paths.is_empty();
    if defaults {
        paths.push("epub.css".into());
    }
    let mut out = Vec::with_capacity(paths.len());
    for (index, source) in paths.into_iter().enumerate() {
        let bytes = if defaults {
            let dirs: Vec<_> = context.state.all_data_dirs().map(Into::into).gather();
            let css = if context.compat_mode().is_native() {
                weavon_data::cold::EPUB_CSS
            } else {
                weavon_data::cold::EPUB_DEFAULT_CSS
            };
            first_file(&dirs, &source, context)?
                .unwrap_or_else(|| weavon_data::cold::get(css).as_bytes().to_vec())
        } else {
            let bytes = stylesheet(&source, fonts, context)?;
            match std::str::from_utf8(&bytes) {
                Ok(text) if context.compat_mode().is_native() => {
                    super::css::package(text, &source, fonts, resources, context)?.into_bytes()
                }
                _ => bytes,
            }
        };
        resources.charge(bytes.len())?;
        let id = weavon_data::prefix_u64("stylesheet", (index + 1) as u64);
        out.push(Resource {
            href: weavon_data::concat3("styles/", &id, ".css"),
            id,
            mime: "text/css".into(),
            bytes,
        });
    }
    Ok(out)
}

/// Reads a stylesheet as Pandoc does: a plain file path, without the resource
/// path, URLs or data URIs. Under `--sandbox` Pandoc finds a stylesheet only
/// when a different option, such as `--epub-embed-font`, names the same file.
fn stylesheet(source: &str, fonts: &[weavon_ast::Text], context: &mut Context) -> Result<Vec<u8>> {
    let file = if context.host().is_sandboxed() {
        fonts
            .iter()
            .find(|font| path::is_same_file(font, source))
            .ok_or_else(|| missing(source))?
    } else {
        source
    };
    let limit = usize::try_from(context.limits.max_resource_size).unwrap_or(usize::MAX);
    context
        .host()
        .read_file_limited(file, limit)
        .map_err(|error| match error.kind() {
            ErrorKind::FileTooLarge => super::app_error(&error),
            _ => io_error(source, "openBinaryFile", &error).into(),
        })
}

pub(super) fn font(source: &str, context: &mut Context) -> Result<Resource> {
    let name = path::basename(source);
    if path::resolve("", name).as_deref() != Some(name) {
        return Err(missing(source));
    }
    let item = fetch(source, context)?;
    let native = context.compat_mode().is_native();
    let mut id = clean(name, "-");
    if native && !id.starts_with(char::is_alphabetic) {
        id.insert_str(0, "font_");
    }
    let mime = match name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .as_deref()
    {
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        _ => item.mime.as_deref().unwrap_or(OCTET_STREAM),
    };
    Ok(Resource {
        id,
        href: if native {
            weavon_data::concat2("fonts/", &font_file(name))
        } else {
            weavon_data::concat2("fonts/", name)
        },
        mime: mime.into(),
        bytes: item.contents,
    })
}

pub(super) fn font_file(name: &str) -> String {
    clean(name, "-_.")
}

/// Puts `_` in place of each character that is not a letter, a digit or one
/// of the characters in `kept`.
pub(super) fn clean(name: &str, kept: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || kept.contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}
