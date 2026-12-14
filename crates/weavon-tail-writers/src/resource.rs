use crate::CrateResult as Result;
use weavon_archive::media::decode_data_uri;
use weavon_core::{Context, Error};

pub(super) fn fetch(source: &str, context: &mut Context) -> Result<Vec<u8>> {
    let limit = context.limits.max_resource_size;
    let missing = |name: &str| Error::ResourceNotFound(weavon_core::shared::text_from(name));
    let bytes = if let Some(item) = context.media.get(source) {
        if item.contents.len() as u64 > limit {
            return Err(crate::BoxError::from(oversize(source)));
        }
        item.contents.clone()
    } else if source.starts_with("data:") {
        decode_data_uri(source, limit)
            .map(|(_, bytes)| bytes)
            .ok_or_else(|| missing(source))?
    } else if source.starts_with("https://")
        || source.starts_with("http://")
        || source.starts_with("//")
    {
        let url = if source.starts_with("//") {
            let https = context
                .state
                .source_url
                .as_ref()
                .is_some_and(|url| url.starts_with("https:"));
            weavon_data::concat3(if https { "https" } else { "http" }, ":", source)
        } else {
            source.to_owned()
        };
        let headers = context.state.request_headers.clone();
        context.host().fetch_url(&url, &headers)?.0
    } else if let Some(resolved) =
        weavon_core::resolve_resource_url(context.state.source_url.as_deref(), source)
    {
        let headers = context.state.request_headers.clone();
        context.host().fetch_url(&resolved, &headers)?.0
    } else {
        let resource = weavon_core::local_resource(source, context.compat_mode());
        let path = match &resource {
            weavon_core::LocalResource::Path(name)
            | weavon_core::LocalResource::FileUri { path: name, .. } => name.as_str(),
            weavon_core::LocalResource::InvalidFileUri => return Err(missing(source).into()),
            weavon_core::LocalResource::InvalidScheme => {
                return Err(Error::Http {
                    url: weavon_core::shared::text_from(source),
                    message: weavon_core::shared::text_owned(weavon_core::invalid_scheme_message(
                        source,
                    )),
                }
                .into());
            }
        };
        let directories = if path.starts_with('/') || context.state.resource_path.is_empty() {
            vec![weavon_core::Text::default()]
        } else {
            context.state.resource_path.clone()
        };
        let mut bytes = None;
        for dir in directories {
            let full = if dir.is_empty() || dir == "." {
                path.to_owned()
            } else {
                weavon_data::concat3(&dir, "/", path)
            };
            match context
                .host()
                .read_file_limited(&full, usize::try_from(limit).unwrap_or(usize::MAX))
            {
                Ok(data) => {
                    bytes = Some(data);
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::FileTooLarge => {
                    return Err(crate::BoxError::from(oversize(source)));
                }
                Err(_) => {}
            }
        }
        bytes.ok_or_else(|| missing(path))?
    };
    if bytes.len() as u64 > limit {
        return Err(crate::BoxError::from(oversize(source)));
    }
    Ok(bytes)
}

fn oversize(source: &str) -> Error {
    crate::app_err_fmt(format_args!(
        "The resource '{source}' exceeds the size limit."
    ))
}
