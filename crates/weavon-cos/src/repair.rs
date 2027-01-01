use crate::gather::Gather as _;
use std::collections::VecDeque;
use std::ops::Range;

use weavon_core::byte_source::{ByteSource, SliceSource};

use crate::cursor::{Cursor, read_range};
use crate::doc::{CosDoc, encrypts};
use crate::error::{CosError, Fault, Result, skip_damage};
use crate::limits::{CosLimits, Limit};
use crate::map::CosMap;
use crate::object::{Dict, Indirect, ObjRef, Object};
use crate::parser::Parser;
use crate::sort::sorted_by;
use crate::syntax::{is_regular, is_whitespace};
use crate::xref::XrefEntry;

const CHUNK: usize = 1 << 20;
const LOOK_BEHIND: usize = 128;
const LOOK_AHEAD: usize = 8;
const MAX_TRAILERS: usize = 16;
const TRAILER_LEN: usize = 16 * 1024;

pub(crate) struct Scan {
    pub(crate) index: CosMap<u32, XrefEntry>,
    pub(crate) trailer: Option<Dict>,
}

pub(crate) fn scan(src: &dyn ByteSource, limits: &CosLimits) -> Result<Scan> {
    let mut index = CosMap::new();
    let trailer = headers_and_trailer(src, limits, &mut |r, offset| {
        if index.len() >= limits.max_objects as usize && !index.contains_key(&r.num) {
            return Err(Fault::limit(Limit::Objects));
        }
        index.insert(
            r.num,
            XrefEntry::InUse {
                offset,
                generation: r.generation,
            },
        );
        Ok(())
    })?;
    Ok(Scan { index, trailer })
}

pub(crate) fn headers_and_trailer(
    src: &dyn ByteSource,
    limits: &CosLimits,
    visit: &mut dyn FnMut(ObjRef, u64) -> Result<()>,
) -> Result<Option<Dict>> {
    let mut trailers = VecDeque::with_capacity(MAX_TRAILERS);
    let mut window: Vec<u8> = Vec::new();
    let mut base = 0u64;
    let mut done = 0u64;
    loop {
        limits.check()?;
        let read_at = base + window.len() as u64;
        let chunk = read_range(src, read_at, CHUNK)?;
        let at_end = read_at + chunk.len() as u64 >= src.len();
        window.extend_from_slice(&chunk);
        let end = if at_end {
            window.len()
        } else {
            window.len() - LOOK_AHEAD
        };
        let first = usize::try_from(done.saturating_sub(base)).unwrap_or(usize::MAX);
        for at in first..end {
            if window[at..].starts_with(b"obj") && ends_at(&window, at + 3) {
                if let Some((r, start)) = header_before(&window, at, base) {
                    visit(r, base + start as u64)?;
                }
            } else if window[at..].starts_with(b"trailer")
                && ends_at(&window, at + 7)
                && ((at > 0 && !is_regular(window[at - 1])) || base + at as u64 == 0)
            {
                if trailers.len() == MAX_TRAILERS {
                    trailers.pop_front();
                }
                trailers.push_back(base + at as u64 + 7);
            }
        }
        done = base + end as u64;
        if at_end {
            break;
        }
        let drop = window.len().saturating_sub(LOOK_BEHIND);
        window.drain(..drop);
        base += drop as u64;
    }
    let mut newest = None;
    for &at in trailers.iter().rev() {
        match read_trailer(src, at, limits)? {
            Some(trailer) if encrypts(&trailer) => return Err(CosError::Encrypted.into()),
            Some(trailer) => {
                newest.get_or_insert(trailer);
            }
            None => {}
        }
    }
    Ok(newest)
}

fn read_trailer(src: &dyn ByteSource, at: u64, limits: &CosLimits) -> Result<Option<Dict>> {
    let bytes = read_range(src, at, TRAILER_LEN)?;
    let window = SliceSource(bytes.as_slice());
    let mut cur = Cursor::new(&window, 0, limits);
    Ok(match skip_damage(Parser::new(&mut cur).object(0))? {
        Some(Object::Dict(dict)) if dict.get_ref(b"Root").is_some() => Some(dict),
        _ => None,
    })
}

fn ends_at(window: &[u8], at: usize) -> bool {
    window.get(at).is_none_or(|&byte| !is_regular(byte))
}

fn header_before(window: &[u8], at: usize, base: u64) -> Option<(ObjRef, usize)> {
    let (num, generation) =
        object_header(window, at, |bytes, end| back(bytes, end, is_whitespace))?;
    let sized = generation.len() <= 5 && num.len() <= 10;
    let separated = num
        .start
        .checked_sub(1)
        .map_or(base == 0, |before| !is_regular(window[before]));
    if generation.end == at || !sized || !separated {
        return None;
    }
    let start = num.start;
    let r = ObjRef::new(
        parse_digits(&window[num])?,
        parse_digits(&window[generation])?,
    );
    Some((r, start))
}

fn back(bytes: &[u8], end: usize, test: fn(u8) -> bool) -> usize {
    bytes
        .get(..end)
        .unwrap_or_default()
        .iter()
        .rposition(|&byte| !test(byte))
        .map_or(0, |found| found + 1)
}

/// Finds the object number and the generation before the `obj` keyword at
/// `at`, and returns the places of their digits. `skip_back` returns the start
/// of the space that ends at an offset. The caller checks the byte before the
/// object number, the space before `obj` and the number of digits. An `at`
/// past the end of `bytes` counts as the end.
#[inline(never)]
pub fn object_header(
    bytes: &[u8],
    at: usize,
    skip_back: impl Fn(&[u8], usize) -> usize,
) -> Option<(Range<usize>, Range<usize>)> {
    let digits_before = |at: usize| {
        let end = skip_back(bytes, at).min(at);
        back(bytes, end, |byte| byte.is_ascii_digit())..end
    };
    let generation = digits_before(at.min(bytes.len()));
    let num = digits_before(generation.start);
    (!generation.is_empty() && !num.is_empty() && num.end < generation.start)
        .then_some((num, generation))
}

fn parse_digits<T: std::str::FromStr>(digits: &[u8]) -> Option<T> {
    std::str::from_utf8(digits).ok()?.parse().ok()
}

pub(crate) struct Findings {
    pub(crate) compressed: CosMap<u32, XrefEntry>,
    catalog: Option<ObjRef>,
    xref_dict: Option<Dict>,
}

#[inline(never)]
pub(crate) fn inspect(doc: &CosDoc<'_>) -> Result<Findings> {
    let objects: Vec<(u64, ObjRef)> = doc
        .index()
        .iter()
        .filter_map(|(&num, entry)| match *entry {
            XrefEntry::InUse { offset, generation } => Some((offset, ObjRef::new(num, generation))),
            _ => None,
        })
        .gather();
    let mut findings = Findings {
        compressed: CosMap::new(),
        catalog: None,
        xref_dict: None,
    };
    for (_, r) in sorted_by(objects, Ord::cmp) {
        doc.limits().check()?;
        match skip_damage(doc.load_object(r))? {
            Some(Indirect::Stream(stream)) if stream.dict.has_name(b"Type", b"ObjStm") => {
                findings.add_compressed(doc, r.num)?;
            }
            Some(Indirect::Stream(stream)) if stream.dict.has_name(b"Type", b"XRef") => {
                if encrypts(&stream.dict) {
                    return Err(CosError::Encrypted.into());
                }
                findings.xref_dict = Some(stream.dict)
            }
            Some(Indirect::Object(Object::Dict(dict))) if dict.has_name(b"Type", b"Catalog") => {
                findings.catalog = Some(r)
            }
            _ => {}
        }
    }
    Ok(findings)
}

impl Findings {
    fn add_compressed(&mut self, doc: &CosDoc<'_>, stream: u32) -> Result<()> {
        let Some(objstm) = skip_damage(doc.object_stream(stream, &mut Vec::new()))? else {
            return Ok(());
        };
        let found = doc.index();
        for (&(num, _), index) in objstm.objects.iter().zip(0u32..) {
            if found.contains_key(&num) || self.compressed.contains_key(&num) {
                continue;
            }
            if found.len() + self.compressed.len() >= doc.limits().max_objects as usize {
                return Err(Fault::limit(Limit::Objects));
            }
            self.compressed
                .insert(num, XrefEntry::Compressed { stream, index });
        }
        Ok(())
    }
}

pub(crate) fn trailer(scanned: Option<Dict>, findings: Findings, size: i64) -> Result<Dict> {
    let has_root = |dict: &Dict| dict.get_ref(b"Root").is_some();
    let mut trailer = scanned
        .or(findings.xref_dict.filter(has_root))
        .unwrap_or_default();
    if !has_root(&trailer) {
        let catalog = findings
            .catalog
            .ok_or_else(|| Fault::malformed(0, cold!("the repair scan found no catalog")))?;
        trailer.set("Root", Object::Ref(catalog));
    }
    for key in [
        "Prev",
        "XRefStm",
        "Type",
        "W",
        "Index",
        "Filter",
        "DecodeParms",
        "Length",
    ] {
        trailer.remove(key.as_bytes());
    }
    trailer.set("Size", Object::Int(size));
    Ok(trailer)
}
