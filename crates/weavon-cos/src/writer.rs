use std::collections::BTreeMap;
use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use weavon_core::byte_source::SliceSource;
use weavon_core::revision::Sha256Digest;
use weavon_core::shared::sha256_parts;

use crate::document::CosDocument;
use crate::error::{CosError, CosErrorKind};
use crate::limits::CosLimits;
use crate::object::{CosStream, CosValue, Dict, ObjId, StreamData};
use crate::serialize::{write_name, write_value};
use crate::xref::{self, Entry, XrefKind};

const COMPUTED_KEYS: [&[u8]; 10] = [
    b"Size",
    b"Prev",
    b"ID",
    b"XRefStm",
    b"Type",
    b"W",
    b"Index",
    b"Length",
    b"Filter",
    b"DecodeParms",
];

const MAX_TABLE_OFFSET: u64 = 9_999_999_999;

enum Change {
    Set(ObjId, CosValue),
    Delete(ObjId),
}

#[derive(Clone, Copy)]
enum Row {
    InUse { offset: u64, generation: u16 },
    Free { next: u32, generation: u16 },
}

/// The output of [`IncrementalWriter::finish_and_verify`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct IncrementalOutput {
    /// The original bytes, then the new revision.
    pub bytes: Vec<u8>,
    /// The SHA-256 of the original bytes.
    pub source_sha256: Sha256Digest,
    /// The SHA-256 of `bytes`.
    pub output_sha256: Sha256Digest,
    /// The number of original bytes at the start of `bytes`.
    pub original_len: usize,
    /// The offset of the new cross-reference section.
    pub new_startxref: u64,
    /// Each object that the new revision writes, in the order of the
    /// object numbers.
    pub updated_ids: Vec<ObjId>,
    /// Each object that the new revision marks free.
    pub deleted_ids: Vec<ObjId>,
}

/// Appends one revision to a PDF file. The original bytes stay the first
/// bytes of the output, unchanged.
///
/// The new cross-reference section has the form of the newest section of
/// the original, which is a table with a trailer or a cross-reference stream.
pub struct IncrementalWriter<'a> {
    original: &'a [u8],
    source_sha256: Sha256Digest,
    base: CosDocument<SliceSource<&'a [u8]>>,
    base_size: u32,
    next_number: u32,
    changes: BTreeMap<u32, Change>,
    trailer: Dict,
}

impl<'a> IncrementalWriter<'a> {
    /// Opens the PDF file `original` for an update.
    ///
    /// # Errors
    ///
    /// [`CosErrorKind::StaleRevision`] when `expected_sha256` differs from
    /// the SHA-256 of `original`, and the errors of [`CosDocument::open`].
    pub fn open(
        original: &'a [u8],
        expected_sha256: Option<Sha256Digest>,
        limits: CosLimits,
    ) -> Result<Self, CosError> {
        let source_sha256 = Sha256Digest::of(original);
        if let Some(expected) = expected_sha256
            && expected != source_sha256
        {
            return Err(CosError::new(
                CosErrorKind::StaleRevision,
                format!(
                    "the source has the SHA-256 {source_sha256}, and the edit expects {expected}"
                ),
            ));
        }
        let base = CosDocument::open_bytes(original, limits)?;
        let base_size = xref::trailer_size(base.trailer(), &limits)?;
        Ok(IncrementalWriter {
            original,
            source_sha256,
            base,
            base_size,
            next_number: base_size.max(1),
            changes: BTreeMap::new(),
            trailer: Dict::new(),
        })
    }

    /// Returns the original document, to read its objects.
    pub fn base(&mut self) -> &mut CosDocument<SliceSource<&'a [u8]>> {
        &mut self.base
    }

    /// Returns a new object number with generation 0. The first new number
    /// is the `/Size` of the original trailer.
    ///
    /// # Errors
    ///
    /// [`CosErrorKind::Limit`] when the number reaches
    /// [`CosLimits::max_objects`].
    pub fn alloc_id(&mut self) -> Result<ObjId, CosError> {
        let id = ObjId::new(self.next_number, 0)
            .filter(|id| id.number() < self.base.limits().max_objects)
            .ok_or_else(|| CosError::limit("the new object numbers reach max_objects"))?;
        self.next_number += 1;
        Ok(id)
    }

    /// Writes `value` as object `id`. The object `id` is an object of the
    /// original with its generation, a free object with the generation of
    /// its free entry, or a number from [`IncrementalWriter::alloc_id`].
    ///
    /// # Errors
    ///
    /// [`CosErrorKind::NotFound`] when `id` is none of these.
    pub fn set_object(&mut self, id: ObjId, value: CosValue) -> Result<(), CosError> {
        self.check_target(id)?;
        if let CosValue::Stream(stream) = &value {
            self.stream_data(stream)?;
        }
        self.changes.insert(id.number(), Change::Set(id, value));
        Ok(())
    }

    /// Writes a stream as object `id`, with the bytes `data`. With
    /// `compress`, the writer compresses `data` and puts `/FlateDecode`
    /// first in `/Filter`. The writer sets `/Length`.
    ///
    /// # Errors
    ///
    /// The errors of [`IncrementalWriter::set_object`].
    pub fn set_stream(
        &mut self,
        id: ObjId,
        mut dict: Dict,
        data: Vec<u8>,
        compress: bool,
    ) -> Result<(), CosError> {
        let data = if compress {
            add_flate(&mut dict);
            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
            encoder
                .write_all(&data)
                .and_then(|()| encoder.finish())
                .map_err(CosError::from)?
        } else {
            data
        };
        self.set_object(id, CosValue::Stream(CosStream::new(dict, data)))
    }

    /// Marks object `id` of the original free. The free entry gets the next
    /// generation.
    ///
    /// # Errors
    ///
    /// [`CosErrorKind::NotFound`] when the original has no object `id` in
    /// use and `id` is not a new number of this writer.
    pub fn delete_object(&mut self, id: ObjId) -> Result<(), CosError> {
        let number = id.number();
        if number >= self.base_size && number < self.next_number && id.generation() == 0 {
            self.changes.remove(&number);
            return Ok(());
        }
        let in_use = match self.base.entry(number)? {
            Some(Entry::InFile { generation, .. }) => generation == id.generation(),
            Some(Entry::InStream { .. }) => id.generation() == 0,
            _ => false,
        };
        if number >= self.base_size || !in_use {
            return Err(CosError::not_found(format!(
                "the document has no object {id} in use"
            )));
        }
        self.changes.insert(number, Change::Delete(id));
        Ok(())
    }

    /// Sets the entry `key` of the new trailer, for example `/Info` or
    /// `/Root`. The new trailer has each other entry of the original.
    ///
    /// # Errors
    ///
    /// [`CosErrorKind::Malformed`] for an entry that the writer computes,
    /// which is `/Size`, `/Prev`, `/ID`, `/XRefStm` or an entry of a
    /// cross-reference stream.
    pub fn set_trailer_entry(&mut self, key: Vec<u8>, value: CosValue) -> Result<(), CosError> {
        if COMPUTED_KEYS.contains(&key.as_slice()) {
            return Err(CosError::malformed(format!(
                "the writer computes the trailer entry /{}",
                String::from_utf8_lossy(&key)
            )));
        }
        self.trailer.insert(key, value);
        Ok(())
    }

    /// Writes the new revision, opens the output again and checks it.
    ///
    /// The check finds the original bytes at the start of the output, the
    /// original revisions in the `/Prev` chain, each written object with
    /// its value, each deleted object free and each trailer entry.
    ///
    /// # Errors
    ///
    /// [`CosErrorKind::VerifyFailed`] when a check fails, and
    /// [`CosErrorKind::Malformed`] or [`CosErrorKind::Limit`] for a value
    /// that the writer cannot write.
    pub fn finish_and_verify(mut self) -> Result<IncrementalOutput, CosError> {
        let limits = *self.base.limits();
        let mut out = Vec::new();
        out.try_reserve(self.original.len() + 4096)
            .map_err(|_| CosError::limit("the memory for the output is not available"))?;
        out.extend_from_slice(self.original);
        if !matches!(self.original.last(), Some(b'\n' | b'\r')) {
            out.push(b'\n');
        }
        let body_start = out.len();
        let mut rows = BTreeMap::new();
        let mut updated_ids = Vec::new();
        let mut deleted_ids = Vec::new();
        for change in self.changes.values() {
            match change {
                Change::Set(id, value) => {
                    let offset = self.offset(&out)?;
                    rows.insert(
                        id.number(),
                        Row::InUse {
                            offset,
                            generation: id.generation(),
                        },
                    );
                    self.write_object(&mut out, *id, value, limits.max_nesting_depth)?;
                    updated_ids.push(*id);
                }
                Change::Delete(id) => deleted_ids.push(*id),
            }
        }
        free_list(&deleted_ids, &mut rows);
        let id1 = sha256_parts(&[self.source_sha256.as_bytes(), &out[body_start..]]);
        let new_startxref = self.offset(&out)?;
        let xref_stream = match self.base.xref_kind() {
            XrefKind::Table => None,
            XrefKind::Stream => {
                let id = self.alloc_id()?;
                rows.insert(
                    id.number(),
                    Row::InUse {
                        offset: new_startxref,
                        generation: 0,
                    },
                );
                Some(id)
            }
        };
        let trailer = self.new_trailer(&id1[..16], &rows);
        match xref_stream {
            None => self.write_table(&mut out, &rows, trailer)?,
            Some(id) => write_xref_stream(&mut out, id, &rows, trailer, limits.max_nesting_depth)?,
        }
        out.extend_from_slice(format!("startxref\n{new_startxref}\n%%EOF\n").as_bytes());
        self.verify(&out, new_startxref, &limits)?;
        Ok(IncrementalOutput {
            output_sha256: Sha256Digest::of(&out),
            bytes: out,
            source_sha256: self.source_sha256,
            original_len: self.original.len(),
            new_startxref,
            updated_ids,
            deleted_ids,
        })
    }

    fn check_target(&mut self, id: ObjId) -> Result<(), CosError> {
        let number = id.number();
        let valid = if number >= self.base_size {
            number < self.next_number && id.generation() == 0
        } else {
            match self.base.entry(number)? {
                Some(Entry::InFile { generation, .. }) => generation == id.generation(),
                Some(Entry::InStream { .. }) | None => id.generation() == 0,
                Some(Entry::Free { generation, .. }) => {
                    generation == id.generation() && generation < u16::MAX
                }
            }
        };
        if valid {
            Ok(())
        } else {
            Err(CosError::not_found(format!(
                "the document has no object {id} to write"
            )))
        }
    }

    fn stream_data<'s>(&'s self, stream: &'s CosStream) -> Result<&'s [u8], CosError> {
        match &stream.data {
            StreamData::Owned(bytes) => Ok(bytes),
            StreamData::Range { offset, length } => usize::try_from(*offset)
                .ok()
                .zip(usize::try_from(*length).ok())
                .and_then(|(offset, length)| self.original.get(offset..offset.checked_add(length)?))
                .ok_or_else(|| {
                    CosError::malformed("the bytes of a stream are outside the original file")
                }),
        }
    }

    fn offset(&self, out: &[u8]) -> Result<u64, CosError> {
        (out.len() as u64)
            .checked_sub(self.base.header_offset())
            .filter(|&offset| offset <= MAX_TABLE_OFFSET)
            .ok_or_else(|| {
                CosError::limit("an offset of the output does not fit in a cross-reference row")
            })
    }

    fn write_object(
        &self,
        out: &mut Vec<u8>,
        id: ObjId,
        value: &CosValue,
        depth: usize,
    ) -> Result<(), CosError> {
        out.extend_from_slice(format!("{} {} obj\n", id.number(), id.generation()).as_bytes());
        match value {
            CosValue::Stream(stream) => {
                let data = self.stream_data(stream)?;
                write_value(out, &CosValue::Dict(with_length(&stream.dict, data)), depth)?;
                out.extend_from_slice(b"\nstream\n");
                out.extend_from_slice(data);
                out.extend_from_slice(b"\nendstream");
            }
            other => write_value(out, other, depth)?,
        }
        out.extend_from_slice(b"\nendobj\n");
        Ok(())
    }

    fn new_trailer(&self, id1: &[u8], rows: &BTreeMap<u32, Row>) -> Dict {
        let original = self.base.trailer();
        let id0 = match original.get(&b"ID"[..]).and_then(CosValue::as_array) {
            Some([CosValue::String(first), ..]) => first.clone(),
            _ => self.source_sha256.as_bytes()[..16].to_vec(),
        };
        let mut trailer: Dict = original
            .iter()
            .filter(|(key, _)| !COMPUTED_KEYS.contains(&key.as_slice()))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        trailer.extend(
            self.trailer
                .iter()
                .map(|(key, value)| (key.clone(), value.clone())),
        );
        let prev = self
            .base
            .revisions()
            .first()
            .map_or(0, |revision| revision.startxref);
        let size = rows
            .keys()
            .next_back()
            .map_or(0, |&number| number.saturating_add(1))
            .max(self.base_size);
        trailer.insert(b"Size".to_vec(), CosValue::Int(size.into()));
        trailer.insert(b"Prev".to_vec(), CosValue::Int(prev as i64));
        trailer.insert(
            b"ID".to_vec(),
            CosValue::Array(vec![CosValue::String(id0), CosValue::String(id1.to_vec())]),
        );
        trailer
    }

    fn write_table(
        &self,
        out: &mut Vec<u8>,
        rows: &BTreeMap<u32, Row>,
        trailer: Dict,
    ) -> Result<(), CosError> {
        out.extend_from_slice(b"xref\n");
        for (first, run) in runs(rows) {
            out.extend_from_slice(format!("{first} {}\n", run.len()).as_bytes());
            for row in run {
                let line = match row {
                    Row::InUse { offset, generation } => {
                        format!("{offset:010} {generation:05} n\r\n")
                    }
                    Row::Free { next, generation } => format!("{next:010} {generation:05} f\r\n"),
                };
                out.extend_from_slice(line.as_bytes());
            }
        }
        out.extend_from_slice(b"trailer\n");
        write_value(
            out,
            &CosValue::Dict(trailer),
            self.base.limits().max_nesting_depth,
        )?;
        out.push(b'\n');
        Ok(())
    }

    fn verify(&self, out: &[u8], new_startxref: u64, limits: &CosLimits) -> Result<(), CosError> {
        if out.get(..self.original.len()) != Some(self.original) {
            return Err(CosError::verify(
                "the output does not start with the original bytes",
            ));
        }
        let mut written = CosDocument::open_bytes(out, *limits).map_err(|error| {
            CosError::verify(format!("the output does not open again. {error}"))
        })?;
        let chain = |revisions: &[xref::XrefRevision]| {
            revisions
                .iter()
                .map(|revision| revision.startxref)
                .collect::<Vec<_>>()
        };
        let (new_chain, old_chain) = (chain(written.revisions()), chain(self.base.revisions()));
        if new_chain.first() != Some(&new_startxref)
            || new_chain.get(1..) != Some(old_chain.as_slice())
        {
            return Err(CosError::verify(
                "the /Prev chain of the output does not keep the original revisions",
            ));
        }
        for change in self.changes.values() {
            match change {
                Change::Set(id, value) => {
                    let read = written.get_object(*id).map_err(|error| {
                        CosError::verify(format!("object {id} does not read back. {error}"))
                    })?;
                    let same = match (value, &read) {
                        (CosValue::Stream(want), CosValue::Stream(have)) => {
                            let data = self.stream_data(want)?;
                            with_length(&want.dict, data) == have.dict
                                && written.stream_bytes(have)? == data
                        }
                        (want, have) => want == have,
                    };
                    if !same {
                        return Err(CosError::verify(format!(
                            "object {id} reads back with a different value"
                        )));
                    }
                }
                Change::Delete(id) => match written.get_object(*id) {
                    Err(error) if error.kind() == CosErrorKind::NotFound => {}
                    _ => return Err(CosError::verify(format!("object {id} is still in use"))),
                },
            }
        }
        for (key, value) in &self.trailer {
            if written.trailer().get(key) != Some(value) {
                let mut name = Vec::new();
                write_name(&mut name, key);
                return Err(CosError::verify(format!(
                    "the trailer entry {} reads back with a different value",
                    String::from_utf8_lossy(&name)
                )));
            }
        }
        Ok(())
    }
}

fn add_flate(dict: &mut Dict) {
    let flate = CosValue::Name(b"FlateDecode".to_vec());
    let Some(filter) = dict.remove(&b"Filter"[..]) else {
        dict.insert(b"Filter".to_vec(), flate);
        return;
    };
    let filters = match filter {
        CosValue::Array(mut items) => {
            items.insert(0, flate);
            items
        }
        other => vec![flate, other],
    };
    dict.insert(b"Filter".to_vec(), CosValue::Array(filters));
    if let Some(parms) = dict.remove(&b"DecodeParms"[..]) {
        let parms = match parms {
            CosValue::Array(mut items) => {
                items.insert(0, CosValue::Null);
                items
            }
            other => vec![CosValue::Null, other],
        };
        dict.insert(b"DecodeParms".to_vec(), CosValue::Array(parms));
    }
}

fn with_length(dict: &Dict, data: &[u8]) -> Dict {
    let mut dict = dict.clone();
    dict.insert(b"Length".to_vec(), CosValue::Int(data.len() as i64));
    dict
}

fn free_list(deleted: &[ObjId], rows: &mut BTreeMap<u32, Row>) {
    let Some(first) = deleted.first() else {
        return;
    };
    rows.insert(
        0,
        Row::Free {
            next: first.number(),
            generation: u16::MAX,
        },
    );
    for (index, id) in deleted.iter().enumerate() {
        let next = deleted.get(index + 1).map_or(0, |next| next.number());
        let generation = id.generation().saturating_add(1);
        rows.insert(id.number(), Row::Free { next, generation });
    }
}

fn runs(rows: &BTreeMap<u32, Row>) -> Vec<(u32, Vec<Row>)> {
    let mut runs: Vec<(u32, Vec<Row>)> = Vec::new();
    for (&number, &row) in rows {
        match runs.last_mut() {
            Some((first, run)) if u64::from(*first) + run.len() as u64 == u64::from(number) => {
                run.push(row)
            }
            _ => runs.push((number, vec![row])),
        }
    }
    runs
}

fn write_xref_stream(
    out: &mut Vec<u8>,
    id: ObjId,
    rows: &BTreeMap<u32, Row>,
    mut dict: Dict,
    depth: usize,
) -> Result<(), CosError> {
    let largest = rows
        .values()
        .map(|row| match *row {
            Row::InUse { offset, .. } => offset,
            Row::Free { next, .. } => u64::from(next),
        })
        .max()
        .unwrap_or(0);
    let width = (8 - largest.leading_zeros() as usize / 8).max(1);
    let mut data = Vec::new();
    let mut index = Vec::new();
    for (first, run) in runs(rows) {
        index.extend([CosValue::Int(first.into()), CosValue::Int(run.len() as i64)]);
        for row in run {
            let (kind, field, generation) = match row {
                Row::InUse { offset, generation } => (1u8, offset, generation),
                Row::Free { next, generation } => (0, u64::from(next), generation),
            };
            data.push(kind);
            data.extend_from_slice(&field.to_be_bytes()[8 - width..]);
            data.extend_from_slice(&generation.to_be_bytes());
        }
    }
    let int = |value: usize| CosValue::Int(value as i64);
    dict.insert(b"Type".to_vec(), CosValue::Name(b"XRef".to_vec()));
    dict.insert(
        b"W".to_vec(),
        CosValue::Array(vec![int(1), int(width), int(2)]),
    );
    dict.insert(b"Index".to_vec(), CosValue::Array(index));
    dict.insert(b"Length".to_vec(), int(data.len()));
    out.extend_from_slice(format!("{} {} obj\n", id.number(), id.generation()).as_bytes());
    write_value(out, &CosValue::Dict(dict), depth)?;
    out.extend_from_slice(b"\nstream\n");
    out.extend_from_slice(&data);
    out.extend_from_slice(b"\nendstream\nendobj\n");
    Ok(())
}
