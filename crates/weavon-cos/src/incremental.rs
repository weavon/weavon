//! The incremental update (ISO 32000-1, 7.5.6).

use std::collections::BTreeMap;
use std::io::Write;

use weavon_core::shared::Sha256Hasher;

use crate::doc::CosDoc;
use crate::error::{CosError, Result};
use crate::object::{Dict, Name, ObjRef, Object, PdfString};
use crate::serialize::{write_dict, write_object};
use crate::xref::{XrefEntry, XrefKind};

/// The bytes that one step of the copy of the source reads.
const COPY_CHUNK: usize = 64 * 1024;
/// The generation of the head of the free list, object 0.
const FREE_HEAD_GENERATION: u16 = 65535;

/// The form of the cross-reference section that the update writes. It is
/// the form of the newest section of the source.
#[derive(Debug, Clone, Copy)]
enum XrefStyle {
    Table,
    Stream,
}

#[derive(Debug)]
enum Change {
    Object {
        generation: u16,
        object: Object,
    },
    Stream {
        generation: u16,
        dict: Dict,
        data: Vec<u8>,
    },
    Free {
        generation: u16,
    },
}

/// An append-only update of a PDF file.
///
/// [`IncrementalWriter::write_to`] writes each byte of the source
/// unchanged, then the changed objects, a cross-reference section of the
/// form of the newest section of the source, and a trailer whose `/Prev`
/// names the newest section. A signature over the bytes of the source
/// stays valid.
#[derive(Debug)]
pub struct IncrementalWriter<'d, 's> {
    doc: &'d CosDoc<'s>,
    style: XrefStyle,
    prev: u64,
    next_num: u32,
    changes: BTreeMap<u32, Change>,
}

impl<'d, 's> IncrementalWriter<'d, 's> {
    /// Returns a writer with no change for `doc`.
    ///
    /// # Errors
    ///
    /// [`CosError::DamagedXref`] when a repair scan read `doc`, because the
    /// update has no valid section to name in `/Prev`.
    pub fn new(doc: &'d CosDoc<'s>) -> Result<Self> {
        let (style, prev) = match doc.revisions()[0].xref {
            XrefKind::Table { offset } | XrefKind::Hybrid { offset, .. } => {
                (XrefStyle::Table, offset)
            }
            XrefKind::Stream { offset } => (XrefStyle::Stream, offset),
            XrefKind::Repaired => return Err(CosError::DamagedXref),
        };
        Ok(IncrementalWriter {
            doc,
            style,
            prev,
            next_num: doc.size().max(1),
            changes: BTreeMap::new(),
        })
    }

    /// Replaces object `r` with `object`.
    pub fn set_object(&mut self, r: ObjRef, object: Object) {
        self.put(
            r.num,
            Change::Object {
                generation: r.generation,
                object,
            },
        );
    }

    /// Replaces object `r` with a stream. The writer sets `/Length` to the
    /// length of `data`, and writes `data` as it is.
    pub fn set_stream(&mut self, r: ObjRef, dict: Dict, data: Vec<u8>) {
        self.put(
            r.num,
            Change::Stream {
                generation: r.generation,
                dict,
                data,
            },
        );
    }

    /// Adds `object` with a new object number, and returns its reference.
    pub fn add_object(&mut self, object: Object) -> ObjRef {
        let r = ObjRef::new(self.next_num, 0);
        self.set_object(r, object);
        r
    }

    /// Adds a stream with a new object number, and returns its reference.
    pub fn add_stream(&mut self, dict: Dict, data: Vec<u8>) -> ObjRef {
        let r = ObjRef::new(self.next_num, 0);
        self.set_stream(r, dict, data);
        r
    }

    /// Marks object `r` as free. Its next generation is one more.
    pub fn free_object(&mut self, r: ObjRef) {
        self.put(
            r.num,
            Change::Free {
                generation: r.generation.saturating_add(1),
            },
        );
    }

    fn put(&mut self, num: u32, change: Change) {
        self.next_num = self.next_num.max(num.saturating_add(1));
        self.changes.insert(num, change);
    }

    /// Writes the source and the update to `out`. Two calls with the same
    /// changes write the same bytes.
    ///
    /// # Errors
    ///
    /// The errors of the source and of `out`.
    pub fn write_to(&self, out: &mut dyn Write) -> Result<()> {
        let base = copy_source(self.doc, out)?;
        let mut update = Vec::new();
        if !matches!(base.last_byte, Some(b'\n' | b'\r')) {
            update.push(b'\n');
        }
        let mut entries = Vec::new();
        for (&num, change) in &self.changes {
            let offset = base.len + update.len() as u64;
            let entry = match change {
                Change::Object { generation, object } => {
                    write_header(num, *generation, &mut update);
                    write_object(object, &mut update);
                    update.extend_from_slice(b"\nendobj\n");
                    XrefEntry::InUse {
                        offset,
                        generation: *generation,
                    }
                }
                Change::Stream {
                    generation,
                    dict,
                    data,
                } => {
                    write_stream(num, *generation, dict, data, &mut update);
                    XrefEntry::InUse {
                        offset,
                        generation: *generation,
                    }
                }
                Change::Free { generation } => XrefEntry::Free {
                    next: 0,
                    generation: *generation,
                },
            };
            entries.push((num, entry));
        }
        link_free_list(&mut entries);
        let id = self.new_id(&update);
        let xref_offset = base.len + update.len() as u64;
        match self.style {
            XrefStyle::Table => self.write_table(&entries, id, &mut update),
            XrefStyle::Stream => self.write_xref_stream(entries, id, xref_offset, &mut update),
        }
        update.extend_from_slice(format!("startxref\n{xref_offset}\n%%EOF\n").as_bytes());
        out.write_all(&update)?;
        Ok(())
    }

    /// Keeps the first string of the `/ID` of the source and makes a new
    /// second string from the update (ISO 32000-1, 14.4).
    fn new_id(&self, update: &[u8]) -> [PdfString; 2] {
        let old = self.doc.id();
        let mut hasher = Sha256Hasher::new();
        if let Some((_, second)) = old {
            hasher.update(&second.bytes);
        }
        hasher.update(update);
        let digest = PdfString::hex(hasher.finish()[..16].to_vec());
        match old {
            Some((first, _)) => [first.clone(), digest],
            None => [digest.clone(), digest],
        }
    }

    fn trailer(&self, size: u32, id: [PdfString; 2]) -> Dict {
        let mut trailer = Dict::new();
        trailer.insert("Size", Object::Int(i64::from(size)));
        trailer.insert("Prev", Object::Int(self.prev as i64));
        for key in ["Root", "Info"] {
            if let Some(value) = self.doc.trailer().get(key.as_bytes()) {
                trailer.insert(key, value.clone());
            }
        }
        trailer.insert("ID", Object::Array(id.map(Object::String).to_vec()));
        trailer
    }

    fn size(&self, entries: &[(u32, XrefEntry)]) -> u32 {
        let highest = entries.last().map_or(0, |&(num, _)| num.saturating_add(1));
        self.doc.size().max(highest)
    }

    fn write_table(&self, entries: &[(u32, XrefEntry)], id: [PdfString; 2], out: &mut Vec<u8>) {
        out.extend_from_slice(b"xref\n");
        for run in runs(entries) {
            out.extend_from_slice(format!("{} {}\n", run[0].0, run.len()).as_bytes());
            for (_, entry) in run {
                let line = match *entry {
                    XrefEntry::InUse { offset, generation } => {
                        format!("{offset:010} {generation:05} n\r\n")
                    }
                    XrefEntry::Free { next, generation } => {
                        format!("{next:010} {generation:05} f\r\n")
                    }
                    XrefEntry::Compressed { .. } => continue,
                };
                out.extend_from_slice(line.as_bytes());
            }
        }
        out.extend_from_slice(b"trailer\n");
        write_dict(&self.trailer(self.size(entries), id), out);
        out.push(b'\n');
    }

    fn write_xref_stream(
        &self,
        mut entries: Vec<(u32, XrefEntry)>,
        id: [PdfString; 2],
        offset: u64,
        out: &mut Vec<u8>,
    ) {
        let num = self.next_num;
        entries.push((
            num,
            XrefEntry::InUse {
                offset,
                generation: 0,
            },
        ));
        let fields: Vec<[u64; 3]> = entries
            .iter()
            .map(|(_, entry)| match *entry {
                XrefEntry::Free { next, generation } => [0, u64::from(next), u64::from(generation)],
                XrefEntry::InUse { offset, generation } => [1, offset, u64::from(generation)],
                XrefEntry::Compressed { stream, index } => [2, u64::from(stream), u64::from(index)],
            })
            .collect();
        let width = |column: usize| {
            fields
                .iter()
                .map(|row| byte_width(row[column]))
                .max()
                .unwrap_or(1)
        };
        let widths = [1, width(1), width(2)];
        let mut data = Vec::new();
        for row in &fields {
            for (value, width) in row.iter().zip(widths) {
                data.extend_from_slice(&value.to_be_bytes()[8 - width..]);
            }
        }
        let index = runs(&entries)
            .flat_map(|run| {
                [
                    Object::Int(i64::from(run[0].0)),
                    Object::Int(run.len() as i64),
                ]
            })
            .collect();
        let mut dict = self.trailer(self.size(&entries), id);
        dict.insert("Type", Object::Name(Name::from("XRef")));
        dict.insert("Index", Object::Array(index));
        dict.insert(
            "W",
            Object::Array(
                widths
                    .iter()
                    .map(|&width| Object::Int(width as i64))
                    .collect(),
            ),
        );
        write_stream(num, 0, &dict, &data, out);
    }
}

struct Base {
    len: u64,
    last_byte: Option<u8>,
}

fn copy_source(doc: &CosDoc<'_>, out: &mut dyn Write) -> Result<Base> {
    let src = doc.source();
    let len = src.len();
    let mut chunk = vec![0u8; COPY_CHUNK];
    let mut offset = 0u64;
    let mut last_byte = None;
    while offset < len {
        doc.limits().check()?;
        let count = usize::try_from(len - offset).map_or(COPY_CHUNK, |rest| rest.min(COPY_CHUNK));
        src.read_exact_at(offset, &mut chunk[..count])?;
        out.write_all(&chunk[..count])?;
        last_byte = chunk[..count].last().copied();
        offset += count as u64;
    }
    Ok(Base { len, last_byte })
}

fn write_header(num: u32, generation: u16, out: &mut Vec<u8>) {
    out.extend_from_slice(format!("{num} {generation} obj\n").as_bytes());
}

fn write_stream(num: u32, generation: u16, dict: &Dict, data: &[u8], out: &mut Vec<u8>) {
    let mut dict = dict.clone();
    dict.insert("Length", Object::Int(data.len() as i64));
    write_header(num, generation, out);
    write_dict(&dict, out);
    out.extend_from_slice(b"\nstream\n");
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream\nendobj\n");
}

/// Links the free entries into a list whose head is object 0 (ISO
/// 32000-1, 7.5.4). Adds object 0 when an entry is free.
fn link_free_list(entries: &mut Vec<(u32, XrefEntry)>) {
    let free: Vec<u32> = entries
        .iter()
        .filter(|(_, entry)| matches!(entry, XrefEntry::Free { .. }))
        .map(|&(num, _)| num)
        .collect();
    let Some(&first) = free.first() else {
        return;
    };
    for (num, entry) in entries.iter_mut() {
        if let XrefEntry::Free { next, .. } = entry {
            *next = free
                .iter()
                .copied()
                .find(|&later| later > *num)
                .unwrap_or(0);
        }
    }
    let head = XrefEntry::Free {
        next: first,
        generation: FREE_HEAD_GENERATION,
    };
    match entries.first_mut() {
        Some((0, entry)) => *entry = head,
        _ => entries.insert(0, (0, head)),
    }
}

/// Splits entries sorted by number into runs of consecutive numbers.
fn runs(entries: &[(u32, XrefEntry)]) -> impl Iterator<Item = &[(u32, XrefEntry)]> {
    entries.chunk_by(|a, b| b.0 == a.0.saturating_add(1))
}

fn byte_width(value: u64) -> usize {
    (8 - value.leading_zeros() as usize / 8).max(1)
}
