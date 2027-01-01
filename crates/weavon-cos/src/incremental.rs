//! The incremental update (ISO 32000-1, 7.5.6).

use crate::gather::{Gather as _, Put as _};
use std::io::Write;

use weavon_core::shared::Sha256Hasher;

use crate::cursor::read_range;
use crate::doc::CosDoc;
use crate::error::{CosError, CosResult, Fault, Result};
use crate::limits::Limit;
use crate::map::{CosMap, CosSet};
use crate::object::{Dict, ObjRef, Object, PdfString};
use crate::output::{push_obj_header, push_padded, push_startxref, push_u64};
use crate::serialize::{write_dict, write_object};
use crate::xref::{self, XrefEntry, XrefKind};

const COPY_CHUNK: usize = 64 * 1024;
const FREE_HEAD_GENERATION: u16 = 65535;
const MAX_TABLE_OFFSET: u64 = 9_999_999_999;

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

#[derive(Debug, Clone, Copy)]
enum Row {
    InUse { offset: u64, generation: u16 },
    Free { next: u32, generation: u16 },
}

impl Row {
    /// Returns the type and the two fields of the row in a
    /// cross-reference stream (ISO 32000-1, 7.5.8.3).
    fn fields(self) -> [u64; 3] {
        match self {
            Row::Free { next, generation } => [0, u64::from(next), u64::from(generation)],
            Row::InUse { offset, generation } => [1, offset, u64::from(generation)],
        }
    }
}

struct SourceFree {
    num: u32,
    next: u32,
    generation: u16,
}

/// An append-only update of a PDF file.
///
/// [`IncrementalWriter::write_to`] writes each byte of the source
/// unchanged, then the changed objects, a cross-reference section of the
/// form of the newest section of the source, and a trailer whose `/Prev`
/// names the newest section. The bytes that a signature of the source
/// covers do not change. The writer does not read the DocMDP permissions
/// of a signature (ISO 32000-1, 12.8.2.2), so a signature with `/P 1` can
/// still forbid the update.
#[derive(Debug)]
pub struct IncrementalWriter<'d, 's> {
    doc: &'d CosDoc<'s>,
    style: XrefStyle,
    prev: u64,
    next_num: u64,
    changes: CosMap<u32, Change>,
    info: Option<ObjRef>,
}

impl<'d, 's> IncrementalWriter<'d, 's> {
    /// Returns a writer with no change for `doc`.
    ///
    /// # Errors
    ///
    /// [`CosError::DamagedXref`] when a repair scan read `doc`, or when the
    /// source does not end with `startxref`, the offset of its newest
    /// section and `%%EOF` (ISO 32000-1, 7.5.5).
    pub fn new(doc: &'d CosDoc<'s>) -> CosResult<Self> {
        let (style, prev) = match doc.revisions()[0].xref {
            XrefKind::Table { offset } | XrefKind::Hybrid { offset, .. } => {
                (XrefStyle::Table, offset)
            }
            XrefKind::Stream { offset } => (XrefStyle::Stream, offset),
            XrefKind::Repaired => return Err(CosError::DamagedXref),
        };
        if !xref::ends_with_marker(doc.source(), doc.limits())? {
            return Err(CosError::DamagedXref);
        }
        let highest = doc
            .index()
            .keys()
            .max()
            .map_or(0, |&num| u64::from(num) + 1);
        Ok(IncrementalWriter {
            doc,
            style,
            prev,
            next_num: highest.max(u64::from(doc.size())).max(1),
            changes: CosMap::new(),
            info: None,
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
    /// When no object number is left, [`IncrementalWriter::write_to`]
    /// fails with [`CosError::Overflow`].
    pub fn add_object(&mut self, object: Object) -> ObjRef {
        let r = self.new_ref();
        self.set_object(r, object);
        r
    }

    /// Adds a stream with a new object number, and returns its reference.
    /// When no object number is left, [`IncrementalWriter::write_to`]
    /// fails with [`CosError::Overflow`].
    pub fn add_stream(&mut self, dict: Dict, data: Vec<u8>) -> ObjRef {
        let r = self.new_ref();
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

    /// Names object `r` as the document information dictionary in the
    /// trailer of the update.
    pub fn set_info_ref(&mut self, r: ObjRef) {
        self.info = Some(r);
    }

    fn new_ref(&self) -> ObjRef {
        ObjRef::new(u32::try_from(self.next_num).unwrap_or(u32::MAX), 0)
    }

    fn put(&mut self, num: u32, change: Change) {
        self.next_num = self.next_num.max(u64::from(num) + 1);
        self.changes.insert(num, change);
    }

    /// Writes the source and the update to `out`. Two calls with the same
    /// changes write the same bytes.
    ///
    /// # Errors
    ///
    /// [`CosError::Overflow`] before any output when the update needs an
    /// object number above 4294967294, or when an offset of an update with
    /// a cross-reference table has more than 10 digits.
    /// [`CosError::Limit`] before any output when the source and the update
    /// pass [`CosLimits::max_output_len`](crate::CosLimits::max_output_len).
    /// [`CosError::Cancelled`] or [`CosError::Timeout`] when the limits of
    /// the document stop the write, also in the last write to `out`. It also
    /// returns the errors of the source and of `out`.
    pub fn write_to(&self, out: &mut dyn Write) -> CosResult<()> {
        let src = self.doc.source();
        let base_len = src.len();
        let mut update = Vec::new();
        let last = read_range(src, base_len.saturating_sub(1), 1)?;
        if !matches!(last.last(), Some(b'\n' | b'\r')) {
            update.push(b'\n');
        }
        let mut rows = CosMap::new();
        for (&num, change) in self.changes.sorted_refs() {
            self.doc.limits().check()?;
            let offset = base_len + update.len() as u64;
            rows.insert(num, write_change(num, change, offset, &mut update));
        }
        self.link_free_list(&mut rows);
        let size = self.size()?;
        self.check_offsets(&rows)?;
        let xref_offset = base_len + update.len() as u64;
        let old_id = self.doc.id();
        let rows: Vec<(u32, Row)> = rows.into_sorted_vec();
        let planned = self.section(&rows, size, new_id(old_id, None, &[], &[]), xref_offset);
        let total = xref_offset.saturating_add(planned.len() as u64);
        if total > self.doc.limits().max_output_len {
            return Err(CosError::Limit(Limit::OutputLen));
        }
        let source_digest = copy_source(self.doc, out, old_id.is_none())?;
        self.doc.limits().check()?;
        let id = new_id(old_id, source_digest, &update, &rows);
        update.extend(self.section(&rows, size, id, xref_offset));
        out.write_all(&update)?;
        Ok(self.doc.limits().check()?)
    }

    fn section(
        &self,
        rows: &[(u32, Row)],
        size: u32,
        id: [PdfString; 2],
        xref_offset: u64,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        match self.style {
            XrefStyle::Table => self.write_table(rows, size, id, &mut out),
            XrefStyle::Stream => {
                self.write_xref_stream(rows.to_vec(), size, id, xref_offset, &mut out)
            }
        }
        push_startxref(&mut out, xref_offset);
        out
    }

    fn size(&self) -> Result<u32> {
        let size = match self.style {
            XrefStyle::Table => self.next_num,
            XrefStyle::Stream => self.next_num + 1,
        };
        u32::try_from(size).map_err(|_| {
            Fault::overflow(cold!("an object number of the update is above 4294967294"))
        })
    }

    fn check_offsets(&self, rows: &CosMap<u32, Row>) -> Result<()> {
        let too_far = rows
            .values()
            .any(|row| matches!(*row, Row::InUse { offset, .. } if offset > MAX_TABLE_OFFSET));
        if matches!(self.style, XrefStyle::Table) && too_far {
            return Err(Fault::overflow(cold!(
                "an object offset of the update has more than the 10 digits of a cross-reference table"
            )));
        }
        Ok(())
    }

    /// Links the free rows into one list from object 0 (ISO 32000-1, 7.5.4).
    fn link_free_list(&self, rows: &mut CosMap<u32, Row>) {
        let freed: Vec<u32> = rows
            .sorted_refs()
            .into_iter()
            .filter(|&(&num, row)| num != 0 && matches!(row, Row::Free { .. }))
            .map(|(&num, _)| num)
            .gather();
        let kept: Vec<SourceFree> = source_free_list(self.doc)
            .into_iter()
            .filter(|free| !self.changes.contains_key(&free.num))
            .collect();
        let order: Vec<u32> = freed
            .iter()
            .copied()
            .chain(kept.iter().map(|free| free.num))
            .gather();
        let next_of = |place: usize| order.get(place + 1).copied().unwrap_or(0);
        for (place, num) in freed.iter().enumerate() {
            if let Some(Row::Free { next, .. }) = rows.get_mut(num) {
                *next = next_of(place);
            }
        }
        for (place, free) in kept.iter().enumerate() {
            let next = next_of(freed.len() + place);
            if next != free.next {
                let generation = free.generation;
                rows.insert(free.num, Row::Free { next, generation });
            }
        }
        let head = order.first().copied().unwrap_or(0);
        let old_head = match self.doc.xref_entry(0) {
            Some(XrefEntry::Free { next, .. }) => next,
            _ => 0,
        };
        if head != old_head || rows.contains_key(&0) {
            let generation = FREE_HEAD_GENERATION;
            rows.insert(
                0,
                Row::Free {
                    next: head,
                    generation,
                },
            );
        }
    }

    fn trailer(&self, size: u32, id: [PdfString; 2]) -> Dict {
        let mut trailer = Dict::new();
        trailer.set("Size", Object::Int(i64::from(size)));
        trailer.set("Prev", Object::Int(self.prev as i64));
        for key in ["Root", "Info"] {
            if let Some(value) = self.doc.trailer().get(key.as_bytes()) {
                trailer.insert(key, value.clone());
            }
        }
        if let Some(info) = self.info {
            trailer.set("Info", Object::Ref(info));
        }
        trailer.set("ID", Object::Array(id.map(Object::String).to_vec()));
        trailer
    }

    fn write_table(&self, rows: &[(u32, Row)], size: u32, id: [PdfString; 2], out: &mut Vec<u8>) {
        out.extend_from_slice(b"xref\n");
        for run in runs(rows) {
            push_u64(out, u64::from(run[0].0));
            out.push(b' ');
            push_u64(out, run.len() as u64);
            out.push(b'\n');
            for (_, row) in run {
                let (field, generation, tag) = match *row {
                    Row::InUse { offset, generation } => (offset, generation, b" n\r\n"),
                    Row::Free { next, generation } => (u64::from(next), generation, b" f\r\n"),
                };
                push_padded(out, field, 10);
                out.push(b' ');
                push_padded(out, u64::from(generation), 5);
                out.extend_from_slice(tag);
            }
        }
        out.extend_from_slice(b"trailer\n");
        write_dict(&self.trailer(size, id), out);
        out.push(b'\n');
    }

    fn write_xref_stream(
        &self,
        mut rows: Vec<(u32, Row)>,
        size: u32,
        id: [PdfString; 2],
        offset: u64,
        out: &mut Vec<u8>,
    ) {
        let num = self.new_ref().num;
        rows.push((
            num,
            Row::InUse {
                offset,
                generation: 0,
            },
        ));
        let fields: Vec<[u64; 3]> = rows.iter().map(|(_, row)| row.fields()).collect();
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
        let index = runs(&rows)
            .flat_map(|run| {
                [
                    Object::Int(i64::from(run[0].0)),
                    Object::Int(run.len() as i64),
                ]
            })
            .gather();
        let mut dict = self.trailer(size, id);
        dict.insert_name("Type", "XRef");
        dict.set("Index", Object::Array(index));
        dict.set(
            "W",
            Object::Array(
                widths
                    .iter()
                    .map(|&width| Object::Int(width as i64))
                    .gather(),
            ),
        );
        write_stream(num, 0, &dict, &data, out);
    }
}

/// Keeps the first string of the `/ID` of the source and makes a new
/// second string (ISO 32000-1, 14.4).
fn new_id(
    old: Option<(&PdfString, &PdfString)>,
    source_digest: Option<[u8; 32]>,
    update: &[u8],
    rows: &[(u32, Row)],
) -> [PdfString; 2] {
    let mut hasher = Sha256Hasher::new();
    if let Some((_, second)) = old {
        hasher.update(&second.bytes);
    }
    if let Some(digest) = source_digest {
        hasher.update(&digest);
    }
    hasher.update(update);
    for (num, row) in rows {
        hasher.update(&num.to_be_bytes());
        for field in row.fields() {
            hasher.update(&field.to_be_bytes());
        }
    }
    let digest = PdfString::hex(hasher.finish()[..16].to_vec());
    match old {
        Some((first, _)) => [first.clone(), digest],
        None => [digest.clone(), digest],
    }
}

fn source_free_list(doc: &CosDoc<'_>) -> Vec<SourceFree> {
    let mut list = Vec::new();
    let mut seen = CosSet::new();
    seen.insert(0);
    let mut num = 0;
    while let Some(XrefEntry::Free { next, .. }) = doc.xref_entry(num) {
        let Some(XrefEntry::Free {
            next: after,
            generation,
        }) = doc.xref_entry(next)
        else {
            break;
        };
        if !seen.insert(next) {
            break;
        }
        list.put(SourceFree {
            num: next,
            next: after,
            generation,
        });
        num = next;
    }
    list
}

fn write_change(num: u32, change: &Change, offset: u64, out: &mut Vec<u8>) -> Row {
    match change {
        Change::Object { generation, object } => {
            write_header(num, *generation, out);
            write_object(object, out);
            out.extend_from_slice(b"\nendobj\n");
            Row::InUse {
                offset,
                generation: *generation,
            }
        }
        Change::Stream {
            generation,
            dict,
            data,
        } => {
            write_stream(num, *generation, dict, data, out);
            Row::InUse {
                offset,
                generation: *generation,
            }
        }
        Change::Free { generation } => Row::Free {
            next: 0,
            generation: *generation,
        },
    }
}

fn copy_source(doc: &CosDoc<'_>, out: &mut dyn Write, digest: bool) -> Result<Option<[u8; 32]>> {
    let mut hasher = digest.then(Sha256Hasher::new);
    let src = doc.source();
    let len = src.len();
    let mut chunk = vec![0u8; COPY_CHUNK];
    let mut offset = 0u64;
    while offset < len {
        doc.limits().check()?;
        let count = usize::try_from(len - offset).map_or(COPY_CHUNK, |rest| rest.min(COPY_CHUNK));
        let bytes = &mut chunk[..count];
        src.read_exact_at(offset, bytes)?;
        out.write_all(bytes)?;
        if let Some(hasher) = hasher.as_mut() {
            hasher.update(bytes);
        }
        offset += count as u64;
    }
    Ok(hasher.map(Sha256Hasher::finish))
}

fn write_header(num: u32, generation: u16, out: &mut Vec<u8>) {
    push_obj_header(out, num, generation);
}

fn write_stream(num: u32, generation: u16, dict: &Dict, data: &[u8], out: &mut Vec<u8>) {
    let mut dict = dict.clone();
    dict.set("Length", Object::Int(data.len() as i64));
    write_header(num, generation, out);
    write_dict(&dict, out);
    out.extend_from_slice(b"\nstream\n");
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream\nendobj\n");
}

fn runs(rows: &[(u32, Row)]) -> impl Iterator<Item = &[(u32, Row)]> {
    rows.chunk_by(|a, b| b.0 == a.0.saturating_add(1))
}

fn byte_width(value: u64) -> usize {
    (8 - value.leading_zeros() as usize / 8).max(1)
}
