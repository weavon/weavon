use super::{Error, Format, Fuel, Metadata, Result, codec, from_utf8};
use crate::{BudgetError, storage};
use weavon_base::xml::{XmlError, XmlEvent, XmlReader};
use weavon_opc_kernel::xml_ns;

#[derive(Clone, Copy, PartialEq)]
enum Namespace {
    Xmp,
    Terms,
    DublinCore,
    OdfMeta,
    Other,
}

struct Binding<'a> {
    prefix: &'a str,
    depth: usize,
    namespace: Namespace,
}

fn field(
    format: Format,
    name: &str,
    bindings: &[Binding<'_>],
    fuel: &mut Fuel,
) -> Result<Option<bool>> {
    let (prefix, local) = name.split_once(':').unwrap_or(("", name));
    let (namespace, modified) = match (format, local) {
        (Format::Ooxml, "modified") => (Namespace::Terms, true),
        (Format::Ooxml, "created") => (Namespace::Terms, false),
        (Format::Odf, "date") => (Namespace::DublinCore, true),
        (Format::Odf, "creation-date") => (Namespace::OdfMeta, false),
        (Format::Xmp, "ModifyDate") => (Namespace::Xmp, true),
        (Format::Xmp, "CreateDate") => (Namespace::Xmp, false),
        _ => return Ok(None),
    };
    for binding in bindings.iter().rev() {
        fuel.step(1 + prefix.len().min(binding.prefix.len()))?;
        if binding.prefix == prefix {
            return Ok((binding.namespace == namespace).then_some(modified));
        }
    }
    Ok(None)
}

pub(super) fn read(
    format: Format,
    data: &[u8],
    meta: &mut Metadata,
    fuel: &mut Fuel,
) -> Result<()> {
    fuel.step(data.len())?;
    let source = from_utf8(data).map_err(|_| Error::InvalidMetadata)?;
    let declarations = source.matches("xmlns").count();
    let bytes = data
        .len()
        .checked_mul(4)
        .and_then(|n| n.checked_add(source.matches('=').count().checked_mul(160)?))
        .and_then(|n| n.checked_add(declarations.checked_mul(48)?))
        .and_then(|n| n.checked_add(4096))
        .ok_or(BudgetError::Overflow)?;
    let mut bindings = storage::<Binding>(declarations, 32, fuel)?;
    let steps = fuel.steps_left();
    let mut work = Fuel::new(0, steps, 0);
    let result = codec(fuel, bytes, |f| {
        xml_ns::validate(source, f).map_err(|e| match e {
            weavon_opc_kernel::Error::Budget(b) => Error::Limit(b),
            _ => Error::InvalidMetadata,
        })?;
        let mut depth = 0;
        let mut date = None;
        let mut buf = [0; 48];
        let mut used = 0;
        for event in XmlReader::new(source, f) {
            match event.map_err(|e| match e {
                XmlError::Budget(b) => Error::Limit(b),
                _ => Error::InvalidMetadata,
            })? {
                XmlEvent::Start {
                    name,
                    attributes,
                    empty,
                } => {
                    for a in &attributes {
                        let prefix = match a.name {
                            "xmlns" => "",
                            other => match other.strip_prefix("xmlns:") {
                                Some(prefix) => prefix,
                                None => continue,
                            },
                        };
                        let namespace = match a.value.as_ref() {
                            "http://ns.adobe.com/xap/1.0/" => Namespace::Xmp,
                            "http://purl.org/dc/terms/" => Namespace::Terms,
                            "http://purl.org/dc/elements/1.1/" => Namespace::DublinCore,
                            "urn:oasis:names:tc:opendocument:xmlns:meta:1.0" => Namespace::OdfMeta,
                            _ => Namespace::Other,
                        };
                        bindings.push(Binding {
                            prefix,
                            depth,
                            namespace,
                        });
                    }
                    if format == Format::Xmp {
                        for a in &attributes {
                            if a.name.contains(':')
                                && let Some(k) = field(format, a.name, &bindings, &mut work)?
                            {
                                meta.record(k, &a.value);
                            }
                        }
                    }
                    if date.is_some() {
                        meta.invalid = true;
                    } else if !empty && let Some(k) = field(format, name, &bindings, &mut work)? {
                        date = Some((depth, k));
                        used = 0;
                    }
                    if !empty {
                        depth += 1;
                        continue;
                    }
                }
                XmlEvent::End(_) => {
                    depth -= 1;
                    if let Some((owner, k)) = date
                        && owner == depth
                    {
                        if used > 0 {
                            meta.record(k, from_utf8(&buf[..used]).unwrap_or_default());
                        }
                        date = None;
                    }
                }
                XmlEvent::Text(text) | XmlEvent::Cdata(text) if date.is_some() => {
                    let mut bytes = text.as_bytes();
                    if used == 0 {
                        bytes = bytes.trim_ascii_start();
                    }
                    let n = bytes.len().min(buf.len() - used);
                    buf[used..used + n].copy_from_slice(&bytes[..n]);
                    used += n;
                    if !bytes[n..].trim_ascii().is_empty() {
                        meta.invalid = true;
                        date = None;
                    }
                    continue;
                }
                _ => continue,
            }
            while bindings.last().is_some_and(|b| b.depth == depth) {
                bindings.pop();
            }
        }
        Ok(())
    });
    fuel.step(steps - work.steps_left())?;
    result
}
