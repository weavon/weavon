use std::collections::HashMap;
use std::io::ErrorKind;

use crate::CrateResult as Result;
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
        if let Some(value) = self.mapped.get(source) {
            return Ok(value.clone());
        }
        let url = match fetch(source, context) {
            Ok(fetched) => {
                self.add_media(source, fetched)?;
                weavon_data::concat2("../", self.media.last().map_or("", |file| &file.href))
            }
            Err(error) if matches!(*error.0, Error::ResourceNotFound(_) | Error::Http { .. }) => {
                context.report(match *error.0 {
                    Error::Http { url, message } => LogMessage::http_error(source, &url, &message),
                    Error::ResourceNotFound(path) => LogMessage::resource_not_found(source, &path),
                    _ => LogMessage::resource_not_found(source, source),
                });
                weavon_data::concat2("../", source)
            }
            Err(error) => return Err(error),
        };
        self.mapped.insert(source.into(), url.clone());
        Ok(url)
    }

    pub(super) fn add_media(&mut self, source: &str, fetched: Fetched) -> Result<()> {
        self.charge(fetched.contents.len())?;
        // <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> names the file from the type alone, for example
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
        self.media.push(Resource {
            id,
            href,
            mime: fetched.mime.unwrap_or_else(|| OCTET_STREAM.to_owned()),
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
    let (contents, mime) = if source.starts_with("data:") {
        let (mime, contents) = decode_data_uri(source, limit)
            .ok_or_else(|| Error::ResourceNotFound(weavon_core::shared::text_from(source)))?;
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
                return Err(crate::BoxError::from(Error::ResourceNotFound(
                    weavon_core::shared::text_from(source),
                )));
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
        // <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> names the type of a local file from its extension.
        declared.or_else(|| {
            let clean = inferred.split(['?', '#']).next().unwrap_or(inferred);
            let (_, ext) = path::basename(clean).rsplit_once('.')?;
            mime::by_extension(ext).map(str::to_owned)
        })
    };
    Ok(Fetched { contents, mime })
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
    let limit = usize::try_from(context.limits.max_resource_size).unwrap_or(usize::MAX);
    for dir in dirs {
        let full = if dir == "." {
            source.into()
        } else {
            path::join(&dir, source)
        };
        match context.host().read_file_limited(&full, limit) {
            Ok(bytes) => return Ok(bytes),
            Err(error) if error.kind() == ErrorKind::FileTooLarge => {
                return Err(crate::BoxError::from(Error::App(
                    weavon_core::shared::text_owned(error.to_string()),
                )));
            }
            Err(_) => {}
        }
    }
    Err(crate::BoxError::from(Error::ResourceNotFound(
        weavon_core::shared::text_from(source),
    )))
}

pub(super) fn value_text(value: &Val) -> Option<String> {
    match value {
        Val::Simple(doc) => Some(doc.render(None)),
        _ => None,
    }
}

pub(super) fn styles(
    css: Option<&Val>,
    resources: &mut Resources,
    context: &mut Context,
) -> Result<Vec<Resource>> {
    let mut paths: Vec<_> = match css {
        Some(Val::List(items)) => items.iter().filter_map(value_text).collect(),
        Some(value) => value_text(value).into_iter().collect(),
        None => Vec::new(),
    };
    let defaults = paths.is_empty();
    if defaults {
        paths.push("epub.css".into());
    }
    let mut out = Vec::with_capacity(paths.len());
    for (index, source) in paths.into_iter().enumerate() {
        let bytes = if defaults {
            let limit = usize::try_from(context.limits.max_resource_size).unwrap_or(usize::MAX);
            let dirs: Vec<String> = context
                .state
                .all_data_dirs()
                .map(ToOwned::to_owned)
                .collect();
            let mut from_data = None;
            for dir in dirs {
                match context
                    .host()
                    .read_file_limited(&path::join(&dir, &source), limit)
                {
                    Ok(bytes) => {
                        from_data = Some(Ok(bytes));
                        break;
                    }
                    Err(error) if error.kind() == ErrorKind::FileTooLarge => {
                        from_data = Some(Err(error));
                        break;
                    }
                    Err(_) => {}
                }
            }
            match from_data {
                Some(Ok(bytes)) => bytes,
                Some(Err(error)) if error.kind() == ErrorKind::FileTooLarge => {
                    return Err(crate::BoxError::from(Error::App(
                        weavon_core::shared::text_owned(error.to_string()),
                    )));
                }
                _ => {
                    let css = if context.compat_mode().is_native() {
                        weavon_data::cold::get(weavon_data::cold::EPUB_CSS)
                    } else {
                        weavon_data::cold::get(weavon_data::cold::EPUB_DEFAULT_CSS)
                    };
                    css.as_bytes().to_vec()
                }
            }
        } else {
            stylesheet(&source, context)?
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
/// path, URLs or data URIs. Under `--sandbox` Pandoc reads no stylesheet, also
/// when the command line names the file.
fn stylesheet(source: &str, context: &mut Context) -> Result<Vec<u8>> {
    if context.host().is_sandboxed() {
        return Err(crate::BoxError::from(Error::ResourceNotFound(
            weavon_core::shared::text_from(source),
        )));
    }
    let limit = usize::try_from(context.limits.max_resource_size).unwrap_or(usize::MAX);
    (context
        .host()
        .read_file_limited(source, limit)
        .map_err(|error| match error.kind() {
            ErrorKind::FileTooLarge => {
                Error::App(weavon_core::shared::text_owned(error.to_string()))
            }
            _ => io_error(source, "openBinaryFile", &error),
        }))
    .map_err(Into::into)
}

pub(super) fn font(source: &str, context: &mut Context) -> Result<Resource> {
    let name = path::basename(source);
    if path::resolve("", name).as_deref() != Some(name) {
        return Err(crate::BoxError::from(Error::ResourceNotFound(
            weavon_core::shared::text_from(source),
        )));
    }
    let item = fetch(source, context)?;
    let id = file_id(name);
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
        href: weavon_data::concat2("fonts/", name),
        mime: mime.into(),
        bytes: item.contents,
    })
}

pub(super) fn file_id(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}
