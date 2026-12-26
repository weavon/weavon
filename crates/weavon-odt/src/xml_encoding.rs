use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use weavon_archive::xml::{self, XmlError};
use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};
use weavon_core::shared::xml_scan::{Attributes, Kind, Scanner};
use weavon_core::{Context, DecodeTextError, TextEncoding, decode_text};

use crate::reader::Body;

pub(crate) fn decode_xml_bytes(bytes: &[u8]) -> Result<Cow<'_, str>, XmlError> {
    if bytes.starts_with(b"\xEF\xBB\xBF") {
        return xml::decode_utf8(bytes).map(Cow::Borrowed);
    }
    if bytes.starts_with(b"\xFF\xFE")
        || bytes.starts_with(b"\xFE\xFF")
        || (bytes.len() >= 4 && (bytes[0] == 0 || bytes[1] == 0))
    {
        return match decode_text(bytes.to_vec()) {
            Ok(decoded)
                if matches!(
                    decoded.encoding,
                    TextEncoding::Utf16Le | TextEncoding::Utf16Be
                ) =>
            {
                Ok(Cow::Owned(decoded.text))
            }
            Err(
                DecodeTextError::Truncated { offset, .. } | DecodeTextError::Invalid { offset, .. },
            ) => Err(XmlError::NotUtf8 {
                byte: bytes.get(offset).copied().unwrap_or(0),
                offset,
            }),
            _ => Err(XmlError::NotUtf8 {
                byte: bytes.first().copied().unwrap_or(0),
                offset: 0,
            }),
        };
    }
    if bytes.starts_with(b"<?xml")
        && let Ok(tok) = Scanner::new(bytes).read()
        && tok.kind == Kind::Declaration
        && let Ok(body) = std::str::from_utf8(&bytes[tok.body])
    {
        let mut attrs = Attributes::new(body, 3);
        while let Ok(Some(attr)) = attrs.read() {
            if attr.name == "encoding" {
                let enc = attr.value.to_ascii_lowercase();
                if matches!(
                    enc.as_str(),
                    "iso-8859-1"
                        | "iso_8859-1"
                        | "iso8859-1"
                        | "iso88591"
                        | "iso_8859-1:1987"
                        | "iso-ir-100"
                        | "latin1"
                        | "latin-1"
                        | "l1"
                        | "ibm819"
                        | "cp819"
                        | "csisolatin1"
                ) {
                    if bytes.is_ascii() {
                        return xml::decode_utf8(bytes).map(Cow::Borrowed);
                    }
                    let mut out = String::with_capacity(bytes.len() + bytes.len() / 8);
                    for &b in bytes {
                        out.push(char::from(b));
                    }
                    return Ok(Cow::Owned(out));
                }
                if matches!(
                    enc.as_str(),
                    "us-ascii"
                        | "ascii"
                        | "ansi_x3.4-1968"
                        | "iso-ir-6"
                        | "us"
                        | "ibm367"
                        | "cp367"
                        | "csascii"
                ) {
                    if let Some(offset) = bytes.iter().position(|&b| b >= 0x80) {
                        return Err(XmlError::NotUtf8 {
                            byte: bytes[offset],
                            offset,
                        });
                    }
                    return xml::decode_utf8(bytes).map(Cow::Borrowed);
                }
                break;
            }
        }
    }
    xml::decode_utf8(bytes).map(Cow::Borrowed)
}

pub(crate) fn transcode_package(bytes: &[u8], body: Body, context: &Context) -> Option<Vec<u8>> {
    let limits = ArchiveLimits::from_limits(&context.limits);
    let mut archive = Archive::open_in_mode(bytes, limits, context.compat_mode()).ok()?;
    let targets: Vec<String> = archive
        .entry_names()
        .into_iter()
        .filter(|&name| is_package_xml(name, body))
        .map(str::to_owned)
        .collect();
    let mut transcoded: HashMap<String, Vec<u8>> = HashMap::new();
    for name in targets {
        let Ok(Some(part)) = archive.read(&name) else {
            continue;
        };
        let Cow::Owned(decoded) = decode_xml_bytes(&part).ok()? else {
            continue;
        };
        transcoded.insert(name, decoded.into_bytes());
    }
    if transcoded.is_empty() {
        return None;
    }
    let mut writer = ArchiveWriter::with_input_limit(context.limits.max_archive_size);
    if archive.raw_entry(0).is_ok() {
        for raw in archive.raw_entries() {
            let raw = raw.ok()?;
            let replaced = std::str::from_utf8(raw.name())
                .ok()
                .and_then(|name| transcoded.get(name).map(|data| (name, data.as_slice())));
            if let Some((name, data)) = replaced {
                writer.write_stored(name, data).ok()?;
            } else {
                writer.copy_raw(&raw).ok()?;
            }
        }
    } else {
        let mut seen = HashSet::new();
        let all_names: Vec<String> = archive
            .entry_names()
            .into_iter()
            .map(str::to_owned)
            .collect();
        for name in all_names {
            if !seen.insert(name.clone()) {
                continue;
            }
            if let Some(data) = transcoded.get(&name) {
                writer.write_stored(&name, data).ok()?;
            } else if let Ok(Some(data)) = archive.read(&name) {
                writer.write_stored(&name, &data).ok()?;
            }
        }
    }
    writer.finish().ok()
}

fn is_package_xml(name: &str, body: Body) -> bool {
    name == "content.xml"
        || name == "styles.xml"
        || (body != Body::Text && name == "meta.xml")
        || name.ends_with("/content.xml")
}
