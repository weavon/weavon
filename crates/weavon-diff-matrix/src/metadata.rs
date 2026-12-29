use crate::{Error, ExternalTimestamp, Fuel, Result, TimestampSource, Utc, date};
use core::str::from_utf8;
use weavon_opc_kernel::{
    Session,
    opc::{Relationships, Target},
    zip::Index,
};

mod html;
mod pdf;
mod xml;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Text,
    Yaml,
    Html,
    Pdf,
    Ooxml,
    Odf,
    Xmp,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Metadata {
    pub modified: Option<Utc>,
    pub created: Option<Utc>,
    pub fallback: Option<ExternalTimestamp>,
    pub uncertain: bool,
    pub invalid: bool,
    pub conflict: bool,
}

impl Metadata {
    pub fn selected(self) -> (Option<Utc>, TimestampSource) {
        match (self.modified, self.created, self.fallback) {
            (Some(date), _, _) => (Some(date), TimestampSource::InternalModified),
            (_, Some(date), _) => (Some(date), TimestampSource::InternalCreated),
            (_, _, Some(ExternalTimestamp(date))) => (Some(date), TimestampSource::CallerFallback),
            _ => (None, TimestampSource::Absent),
        }
    }

    pub fn reliable(self) -> Option<Utc> {
        self.modified.filter(|m| {
            !self.uncertain
                && !self.invalid
                && !self.conflict
                && self.created.is_none_or(|c| c < *m)
        })
    }

    fn record(&mut self, modified: bool, value: &str) {
        let Some((stamp, uncertain)) = date::parse(value) else {
            self.invalid = true;
            return;
        };
        self.uncertain |= uncertain;
        let slot = if modified {
            &mut self.modified
        } else {
            &mut self.created
        };
        if slot.is_some_and(|old| old != stamp) {
            self.conflict = true;
        }
        *slot = Some(stamp);
    }
}

impl From<weavon_opc_kernel::Error> for Error {
    fn from(e: weavon_opc_kernel::Error) -> Self {
        match e {
            weavon_opc_kernel::Error::Budget(b) => Self::Limit(b),
            _ => Self::InvalidPackage,
        }
    }
}

/// Charge a fixed allocation envelope for codecs with pointer-sized internal records.
fn codec<T>(
    fuel: &mut Fuel,
    bytes: usize,
    operation: impl FnOnce(&mut Fuel) -> Result<T>,
) -> Result<T> {
    fuel.reserve(bytes)?;
    let mut depth = 0;
    while depth < 64 && fuel.enter().is_ok() {
        depth += 1;
    }
    for _ in 0..depth {
        fuel.leave()?;
    }
    let mut local = Fuel::new(bytes, fuel.steps_left(), depth);
    let result = operation(&mut local);
    fuel.step(fuel.steps_left() - local.steps_left())?;
    result
}

/// Read dates only from the selected metadata channel. Missing metadata is valid.
pub fn extract(
    format: Format,
    bytes: &[u8],
    fallback: Option<ExternalTimestamp>,
    fuel: &mut Fuel,
) -> Result<Metadata> {
    fuel.step(bytes.len().max(1))?;
    let mut meta = Metadata {
        fallback,
        ..Metadata::default()
    };
    match format {
        Format::Ooxml | Format::Odf => {
            let budget = bytes
                .len()
                .saturating_mul(4)
                .saturating_add(256 << 10)
                .min(8 << 20);
            let part = codec(fuel, budget, |f| package(format, bytes, f))?;
            if let Some(entry) = part {
                xml::read(format, &entry, &mut meta, fuel)?;
            }
        }
        Format::Pdf => pdf::read(bytes, &mut meta, fuel)?,
        Format::Xmp => xml::read(format, bytes, &mut meta, fuel)?,
        Format::Html | Format::Text | Format::Yaml => {
            let data = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
            if format == Format::Html {
                html::read(data, &mut meta);
            } else if format == Format::Yaml {
                yaml(data, &mut meta);
            } else if let Some((header, _)) = frontmatter(data) {
                yaml(header, &mut meta);
            }
        }
    }
    Ok(meta)
}

fn package(format: Format, bytes: &[u8], fuel: &mut Fuel) -> Result<Option<alloc::vec::Vec<u8>>> {
    let mut session = Session::new(
        core::mem::replace(fuel, Fuel::new(0, 0, 0)),
        weavon_archive::zip::FlateCodec::default(),
    );
    let result = read_package(format, bytes, &mut session);
    *fuel = session.fuel;
    result
}

fn read_package(
    format: Format,
    bytes: &[u8],
    session: &mut Session<'_>,
) -> Result<Option<alloc::vec::Vec<u8>>> {
    const RELS: &str = "_rels/.rels";
    const CORE: &str =
        "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties";
    let index = Index::open(bytes, session)?;
    let read = |path: &str, s: &mut Session<'_>| {
        index.member(path).map(|member| member.read(s)).transpose()
    };
    if format == Format::Odf {
        return Ok(read("meta.xml", session)?);
    }
    if let Some(entry) = read(RELS, session)? {
        let rels = Relationships::parse(RELS, &entry, &mut session.fuel)?;
        let mut core = rels.links().iter().filter(|r| r.relationship_type == CORE);
        if let Some(link) = core.next() {
            let Target::Internal(path) = &link.resolved else {
                return Err(Error::InvalidPackage);
            };
            if core.next().is_some() {
                return Err(Error::InvalidPackage);
            }
            return read(path.as_str(), session)?
                .map(Some)
                .ok_or(Error::InvalidPackage);
        }
    }
    if let Some(entry) = read("docProps/core.xml", session)? {
        return Ok(Some(entry));
    }
    let mut candidates = index.members().map(|m| m.name()).filter(|name| {
        name.strip_prefix("package/services/metadata/core-properties/")
            .is_some_and(|leaf| !leaf.contains('/') && leaf.ends_with(".psmdcp"))
    });
    match (candidates.next(), candidates.next()) {
        (None, _) => Ok(None),
        (Some(path), None) => Ok(read(path, session)?),
        (Some(_), Some(_)) => Err(Error::InvalidPackage),
    }
}

fn unquote(s: &[u8]) -> &[u8] {
    match s {
        [b'"', inner @ .., b'"'] | [b'\'', inner @ .., b'\''] => inner,
        _ => s,
    }
}

fn mapping(line: &[u8]) -> Option<(&[u8], &[u8])> {
    if line.first()?.is_ascii_whitespace() || line.starts_with(b"#") || line.starts_with(b"- ") {
        return None;
    }
    let at = line.iter().enumerate().find_map(|(i, &c)| {
        (c == b':' && line.get(i + 1).is_none_or(u8::is_ascii_whitespace)).then_some(i)
    })?;
    let key = unquote(line[..at].trim_ascii_end());
    (!key.is_empty()).then_some((key, line[at + 1..].trim_ascii()))
}

pub(crate) fn frontmatter(s: &[u8]) -> Option<(&[u8], usize)> {
    let mut lines = s.split_inclusive(|b| *b == b'\n');
    let first = lines.next()?;
    if first.trim_ascii_end() != b"---" {
        return None;
    }
    let mut offset = first.len();
    let mut header = false;
    for line in lines {
        let content = line.trim_ascii_end();
        if offset == first.len() && content.is_empty() {
            return None;
        }
        if matches!(content, b"---" | b"...") {
            return header.then_some((&s[first.len()..offset], offset + line.len()));
        }
        if !content.is_empty()
            && !content[0].is_ascii_whitespace()
            && !content.starts_with(b"#")
            && !line.starts_with(b"- ")
            && !matches!(content, b"]" | b"}")
        {
            mapping(content)?;
            header = true;
        }
        offset += line.len();
    }
    None
}

fn field(key: &str) -> Option<bool> {
    if [
        "modified",
        "updated",
        "lastmod",
        "datemodified",
        "article:modified_time",
        "dcterms.modified",
    ]
    .iter()
    .any(|k| key.eq_ignore_ascii_case(k))
    {
        Some(true)
    } else if [
        "created",
        "date",
        "datepublished",
        "article:published_time",
        "dc.date",
        "dcterms.created",
    ]
    .iter()
    .any(|k| key.eq_ignore_ascii_case(k))
    {
        Some(false)
    } else {
        None
    }
}

fn yaml(data: &[u8], meta: &mut Metadata) {
    let mut started = false;
    for line in data.split(|b| *b == b'\n') {
        let line = line.trim_ascii_end();
        if line.is_empty()
            || line.trim_ascii_start().starts_with(b"#")
            || !started && line.starts_with(b"%")
        {
            continue;
        }
        if line == b"..." || started && line == b"---" {
            break;
        }
        started = true;
        let Some((key, value)) = mapping(line) else {
            continue;
        };
        let Some(modified) = from_utf8(key).ok().and_then(field) else {
            continue;
        };
        let raw = value
            .split(|b| *b == b'#')
            .next()
            .unwrap_or_default()
            .trim_ascii_end();
        let raw = unquote(raw);
        if !raw.is_empty() {
            meta.record(modified, from_utf8(raw).unwrap_or_default());
        }
    }
}
