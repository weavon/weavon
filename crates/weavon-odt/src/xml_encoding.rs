use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use weavon_archive::gather::Gather as _;

use weavon_archive::xml::encoding;
use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};
use weavon_core::{Context, Error};

use crate::reader::Body;

pub(crate) fn transcode_package(
    bytes: &[u8],
    body: Body,
    context: &Context,
) -> weavon_core::Result<Option<Vec<u8>>> {
    let limits = ArchiveLimits::from_limits(&context.limits);
    let Ok(mut archive) = Archive::open_in_mode(bytes, limits, context.compat_mode()) else {
        return Ok(None);
    };
    let targets: Vec<String> = archive
        .entry_names()
        .into_iter()
        .filter(|&name| is_package_xml(name, body))
        .map(str::to_owned)
        .gather();
    let mut transcoded: HashMap<String, Vec<u8>> = HashMap::new();
    for name in targets {
        let Ok(Some(part)) = archive.read(&name) else {
            continue;
        };
        if !encoding::needs_transcoding(&part) {
            continue;
        }
        let decoded = encoding::decode(&part).map_err(|err| Error::Xml {
            file: weavon_core::shared::text_owned(weavon_data::concat3("'", &name, "'")),
            message: err.format_pandoc(),
        })?;
        if let Cow::Owned(text) = decoded {
            transcoded.insert(name, text.into_bytes());
        }
    }
    if transcoded.is_empty() {
        return Ok(None);
    }
    let mut writer = ArchiveWriter::with_input_limit(context.limits.max_archive_size);
    if archive.raw_entry(0).is_ok() {
        for raw in archive.raw_entries() {
            let Ok(raw) = raw else {
                return Ok(None);
            };
            let replaced = std::str::from_utf8(raw.name())
                .ok()
                .and_then(|name| transcoded.get(name).map(|data| (name, data.as_slice())));
            if let Some((name, data)) = replaced {
                if writer.write_stored(name, data).is_err() {
                    return Ok(None);
                }
            } else if writer.copy_raw(&raw).is_err() {
                return Ok(None);
            }
        }
    } else {
        let mut seen = HashSet::new();
        let all_names: Vec<String> = archive
            .entry_names()
            .into_iter()
            .map(str::to_owned)
            .gather();
        for name in all_names {
            if !seen.insert(name.clone()) {
                continue;
            }
            if let Some(data) = transcoded.get(&name) {
                if writer.write_stored(&name, data).is_err() {
                    return Ok(None);
                }
            } else if let Ok(Some(data)) = archive.read(&name)
                && writer.write_stored(&name, &data).is_err()
            {
                return Ok(None);
            }
        }
    }
    Ok(writer.finish().ok())
}

fn is_package_xml(name: &str, body: Body) -> bool {
    name == "content.xml"
        || name == "styles.xml"
        || (body != Body::Text && name == "meta.xml")
        || name.ends_with("/content.xml")
}
