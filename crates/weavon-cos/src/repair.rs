//! The repair scan for a file whose cross-reference data is damaged.
//!
//! The scan reads the file one chunk at a time and records each `N G obj`
//! and each `trailer` keyword. A later object with the same number hides an
//! earlier one, as a later revision does.

use std::collections::HashMap;

use weavon_core::byte_source::ByteSource;

use crate::cursor::{Cursor, read_range};
use crate::doc::CosDoc;
use crate::error::{CosError, Result};
use crate::lexer::{is_regular, is_whitespace};
use crate::limits::{CosLimits, Limit};
use crate::object::{Dict, Indirect, ObjRef, Object};
use crate::parser::Parser;
use crate::xref::XrefEntry;

const CHUNK: usize = 1 << 20;
/// The bytes of the previous chunk that stay for the look-behind of `N G`.
const KEEP: usize = 128;
/// The bytes after a keyword that tell whether the keyword ends there.
const LOOK_AHEAD: usize = 8;

pub(crate) struct Scan {
    pub(crate) index: HashMap<u32, XrefEntry>,
    pub(crate) trailer: Option<Dict>,
}

pub(crate) fn scan(src: &dyn ByteSource, limits: &CosLimits) -> Result<Scan> {
    let mut index = HashMap::new();
    let mut trailers = Vec::new();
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
                    if index.len() >= limits.max_objects as usize && !index.contains_key(&r.num) {
                        return Err(CosError::Limit(Limit::Objects));
                    }
                    index.insert(
                        r.num,
                        XrefEntry::InUse {
                            offset: base + start as u64,
                            generation: r.generation,
                        },
                    );
                }
            } else if window[at..].starts_with(b"trailer")
                && ends_at(&window, at + 7)
                && ((at > 0 && !is_regular(window[at - 1])) || base + at as u64 == 0)
            {
                trailers.push(base + at as u64 + 7);
            }
        }
        done = base + end as u64;
        if at_end {
            break;
        }
        let drop = window.len().saturating_sub(KEEP);
        window.drain(..drop);
        base += drop as u64;
    }
    let trailer = trailers.iter().rev().find_map(|&at| {
        let mut cur = Cursor::new(src, at);
        match Parser::new(&mut cur, limits).object(0) {
            Ok(Object::Dict(dict)) if dict.get_ref(b"Root").is_some() => Some(dict),
            _ => None,
        }
    });
    Ok(Scan { index, trailer })
}

fn ends_at(window: &[u8], at: usize) -> bool {
    window.get(at).is_none_or(|&byte| !is_regular(byte))
}

/// Reads `N G` with white space before `obj` at `at`, and returns the
/// reference and the offset of `N` in the window.
fn header_before(window: &[u8], at: usize, base: u64) -> Option<(ObjRef, usize)> {
    let back = |end: usize, test: fn(u8) -> bool| -> usize {
        window[..end]
            .iter()
            .rposition(|&byte| !test(byte))
            .map_or(0, |found| found + 1)
    };
    let digit = |byte: u8| byte.is_ascii_digit();
    let gen_end = back(at, is_whitespace);
    let gen_start = back(gen_end, digit);
    let num_end = back(gen_start, is_whitespace);
    let num_start = back(num_end, digit);
    let spaced = gen_end < at && num_end < gen_start;
    let sized =
        (1..=5).contains(&(gen_end - gen_start)) && (1..=10).contains(&(num_end - num_start));
    let separated = num_start
        .checked_sub(1)
        .map_or(base == 0, |before| !is_regular(window[before]));
    if !(spaced && sized && separated) {
        return None;
    }
    let num = parse_digits(&window[num_start..num_end])?;
    let generation = parse_digits(&window[gen_start..gen_end])?;
    Some((ObjRef::new(num, generation), num_start))
}

fn parse_digits<T: std::str::FromStr>(digits: &[u8]) -> Option<T> {
    std::str::from_utf8(digits).ok()?.parse().ok()
}

/// What the objects of a repaired index tell about the file.
pub(crate) struct Findings {
    pub(crate) compressed: Vec<(u32, XrefEntry)>,
    catalog: Option<ObjRef>,
    xref_dict: Option<Dict>,
}

/// Reads each object of the repaired index in file order. It lists the
/// objects of each object stream, and finds the last catalog and the last
/// cross-reference stream dictionary.
pub(crate) fn inspect(doc: &CosDoc<'_>) -> Result<Findings> {
    let mut objects: Vec<(u64, ObjRef)> = doc
        .index()
        .iter()
        .filter_map(|(&num, entry)| match *entry {
            XrefEntry::InUse { offset, generation } => Some((offset, ObjRef::new(num, generation))),
            _ => None,
        })
        .collect();
    objects.sort_unstable();
    let mut findings = Findings {
        compressed: Vec::new(),
        catalog: None,
        xref_dict: None,
    };
    for (_, r) in objects {
        doc.limits().check()?;
        match doc.get_object(r) {
            Ok(Indirect::Stream(stream)) if stream.dict.has_name(b"Type", b"ObjStm") => {
                if let Ok(objstm) = doc.object_stream(r.num, &mut Vec::new()) {
                    let entries = objstm.objects.iter().zip(0u32..);
                    findings
                        .compressed
                        .extend(entries.map(|(&(num, _), index)| {
                            (
                                num,
                                XrefEntry::Compressed {
                                    stream: r.num,
                                    index,
                                },
                            )
                        }));
                }
            }
            Ok(Indirect::Stream(stream)) if stream.dict.has_name(b"Type", b"XRef") => {
                findings.xref_dict = Some(stream.dict)
            }
            Ok(Indirect::Object(Object::Dict(dict))) if dict.has_name(b"Type", b"Catalog") => {
                findings.catalog = Some(r)
            }
            _ => {}
        }
    }
    Ok(findings)
}

/// Makes the trailer of a repaired file. It is the last `trailer`
/// dictionary, else the last cross-reference stream dictionary, else a new
/// dictionary that names the last catalog.
pub(crate) fn trailer(scanned: Option<Dict>, findings: Findings, size: i64) -> Result<Dict> {
    let has_root = |dict: &Dict| dict.get_ref(b"Root").is_some();
    let mut trailer = scanned
        .or(findings.xref_dict.filter(has_root))
        .unwrap_or_default();
    if !has_root(&trailer) {
        let catalog = findings
            .catalog
            .ok_or_else(|| CosError::malformed(0, "the repair scan found no catalog"))?;
        trailer.insert("Root", Object::Ref(catalog));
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
    trailer.insert("Size", Object::Int(size));
    Ok(trailer)
}
