use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use weavon_core::byte_source::ByteSource;

use crate::cursor::Cursor;
use crate::error::{CosError, Result, skip_damage};
use crate::limits::{CosLimits, Limit};
use crate::map::{CosMap, CosSet};
use crate::object::{Dict, Indirect, ObjRef, Object, PdfString, StreamRef};
use crate::objstm::{Member, ObjStm, ObjStmCache};
use crate::parser::{Parsed, check_object, parse_indirect};
use crate::repair;
use crate::stream::{self, Codec, Step};
use crate::syntax::ParsePolicy;
use crate::xref::{self, Chain, Revision, Section, Version, XrefEntry, XrefKind};

/// A PDF file that reads its objects from a [`ByteSource`] when a caller
/// asks for them.
///
/// [`CosDoc::open`] reads the header, the trailers and the
/// cross-reference sections. Each object read takes one small window of
/// the source, so the memory does not grow with the size of the file. The
/// document keeps the last decoded object streams in a cache of a few
/// megabytes.
pub struct CosDoc<'s> {
    source: &'s dyn ByteSource,
    limits: CosLimits,
    version: Version,
    revisions: Vec<Revision>,
    index: CosMap<u32, XrefEntry>,
    cache: Mutex<ObjStmCache>,
    decoded: Arc<Mutex<Decoded>>,
}

#[derive(Default)]
struct Decoded {
    total: u64,
    counted_offsets: CosSet<u64>,
}

impl std::fmt::Debug for CosDoc<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CosDoc")
            .field("version", &self.version)
            .field("revisions", &self.revisions)
            .field("objects", &self.index.len())
            .finish_non_exhaustive()
    }
}

impl<'s> CosDoc<'s> {
    /// Reads the header and the cross-reference chain of the PDF file in
    /// `source`.
    ///
    /// When the cross-reference data is damaged, or the trailer names no
    /// catalog that the index finds, a repair scan reads the whole file
    /// for `N G obj` and `trailer` keywords. [`CosLimits::max_repair_len`]
    /// limits it. With [`ParsePolicy::Repair`], a file that is longer than
    /// this limit opens also when its catalog is damaged.
    ///
    /// # Errors
    ///
    /// [`CosError::Encrypted`] for an encrypted file,
    /// [`CosError::Malformed`] for a file that is not a PDF file or that
    /// the repair scan cannot read, [`CosError::Limit`] when the file
    /// passes a limit, and the errors of the source.
    pub fn open(source: &'s dyn ByteSource, limits: CosLimits) -> Result<Self> {
        limits.check()?;
        let version = xref::find_header(source, limits.policy)?;
        let repairable = source.len() <= limits.max_repair_len;
        let mut decoded = Decoded::default();
        let chain = xref::read_chain(source, &limits, &mut decoded.total);
        let decoded = Arc::new(Mutex::new(decoded));
        let chain = match chain {
            Ok(chain) => chain,
            Err(CosError::Malformed { .. }) if repairable => {
                return Self::repaired(source, limits, version, decoded);
            }
            Err(error) => return Err(error),
        };
        let doc = Self::with_chain(source, limits, version, chain, decoded);
        doc.refuse_encrypted()?;
        match doc.catalog() {
            Ok(_) => Ok(doc),
            Err(CosError::Malformed { .. }) if repairable => {
                Self::repaired(source, doc.limits, version, doc.decoded)
            }
            Err(CosError::Malformed { .. }) if doc.limits.policy == ParsePolicy::Repair => Ok(doc),
            Err(error) => Err(error),
        }
    }

    fn with_chain(
        source: &'s dyn ByteSource,
        limits: CosLimits,
        version: Version,
        chain: Chain,
        decoded: Arc<Mutex<Decoded>>,
    ) -> Self {
        CosDoc {
            source,
            limits,
            version,
            revisions: chain.revisions,
            index: chain.index,
            cache: Mutex::new(ObjStmCache::default()),
            decoded,
        }
    }

    fn repaired(
        source: &'s dyn ByteSource,
        limits: CosLimits,
        version: Version,
        decoded: Arc<Mutex<Decoded>>,
    ) -> Result<Self> {
        let scan = repair::scan(source, &limits)?;
        let revisions = vec![Revision {
            xref: XrefKind::Repaired,
            trailer: Dict::new(),
        }];
        let mut doc = Self::with_chain(
            source,
            limits,
            version,
            Chain {
                revisions,
                index: scan.index,
            },
            decoded,
        );
        let mut findings = repair::inspect(&doc)?;
        doc.index
            .extend(std::mem::take(&mut findings.compressed).into_vec());
        let size = doc.index.keys().max().map_or(0, |&num| i64::from(num) + 1);
        doc.revisions[0].trailer = repair::trailer(scan.trailer, findings, size)?;
        doc.refuse_encrypted()?;
        doc.catalog()?;
        Ok(doc)
    }

    fn refuse_encrypted(&self) -> Result<()> {
        if self.revisions.iter().any(|rev| encrypts(&rev.trailer)) {
            return Err(CosError::Encrypted);
        }
        Ok(())
    }

    pub(crate) fn catalog(&self) -> Result<Dict> {
        match self.root().map(|root| self.get_object(root)).transpose()? {
            Some(Indirect::Object(Object::Dict(catalog))) => Ok(catalog),
            _ => Err(CosError::malformed(
                0,
                "the trailer names no catalog dictionary",
            )),
        }
    }

    /// Returns the version of the file header.
    pub fn version(&self) -> Version {
        self.version
    }

    /// Returns the revisions of the file, the newest first.
    pub fn revisions(&self) -> &[Revision] {
        &self.revisions
    }

    /// Returns the trailer of the newest revision.
    pub fn trailer(&self) -> &Dict {
        &self.revisions[0].trailer
    }

    /// Returns the `/Root` reference of the newest trailer, which names the
    /// catalog.
    pub fn root(&self) -> Option<ObjRef> {
        self.trailer().get_ref(b"Root")
    }

    /// Returns the `/Info` reference of the newest trailer.
    pub fn info(&self) -> Option<ObjRef> {
        self.trailer().get_ref(b"Info")
    }

    /// Returns the two strings of the `/ID` array of the newest trailer.
    pub fn id(&self) -> Option<(&PdfString, &PdfString)> {
        match self.trailer().get(b"ID")?.as_array()? {
            [Object::String(first), Object::String(second)] => Some((first, second)),
            _ => None,
        }
    }

    /// Returns one more than the highest object number of the file.
    pub fn size(&self) -> u32 {
        let declared = self
            .trailer()
            .get_int(b"Size")
            .and_then(|size| u32::try_from(size).ok());
        let highest = self
            .index
            .keys()
            .max()
            .map_or(0, |&num| num.saturating_add(1));
        declared.unwrap_or(0).max(highest)
    }

    /// Returns the entry of the newest revision for object `num`.
    pub fn xref_entry(&self, num: u32) -> Option<XrefEntry> {
        self.index.get(&num).copied()
    }

    pub(crate) fn index(&self) -> &CosMap<u32, XrefEntry> {
        &self.index
    }

    pub(crate) fn source(&self) -> &'s dyn ByteSource {
        self.source
    }

    pub(crate) fn limits(&self) -> &CosLimits {
        &self.limits
    }

    /// Returns the indirect object `r`. An object that the index does not
    /// hold, or holds with another generation, is null (ISO 32000-1,
    /// 7.3.10). [`ParsePolicy::Repair`] does not compare the generations.
    ///
    /// # Errors
    ///
    /// [`CosError::Malformed`] when the bytes at the offset of the object
    /// are not that object, [`CosError::Cycle`] when the `/Length` of a
    /// stream refers back to the stream, and the errors of the source.
    pub fn get_object(&self, r: ObjRef) -> Result<Indirect> {
        self.load(r, &mut Vec::new())
    }

    /// Follows `object` to an object that is not a reference. An object
    /// that is not a reference is its own value.
    ///
    /// # Errors
    ///
    /// [`CosError::Cycle`] when the references come back to one of them,
    /// [`CosError::Limit`] after [`CosLimits::max_ref_depth`] references,
    /// and the errors of [`CosDoc::get_object`].
    pub fn resolve(&self, object: &Object) -> Result<Indirect> {
        Ok(self.resolve_with_holder(object)?.1)
    }

    pub(crate) fn resolve_with_holder(
        &self,
        object: &Object,
    ) -> Result<(Option<ObjRef>, Indirect)> {
        self.resolve_in(object, &mut Vec::new())
    }

    fn resolve_in(
        &self,
        object: &Object,
        stack: &mut Vec<ObjRef>,
    ) -> Result<(Option<ObjRef>, Indirect)> {
        let Object::Ref(mut current) = *object else {
            return Ok((None, Indirect::Object(object.clone())));
        };
        let mut seen = Vec::new();
        loop {
            if seen.contains(&current) {
                return Err(CosError::Cycle(current));
            }
            if seen.len() == self.limits.max_ref_depth {
                return Err(CosError::Limit(Limit::RefDepth));
            }
            seen.push(current);
            match self.load(current, stack)? {
                Indirect::Object(Object::Ref(next)) => current = next,
                found => return Ok((Some(current), found)),
            }
        }
    }

    /// Reads the data of `stream` and decodes it with its filters.
    ///
    /// # Errors
    ///
    /// [`CosError::UnsupportedFilter`] for a filter other than
    /// `FlateDecode`, `LZWDecode`, `ASCIIHexDecode`, `ASCII85Decode` and
    /// `RunLengthDecode`, [`CosError::Limit`] when the decoded data passes
    /// [`CosLimits::max_decoded_len`] or
    /// [`CosLimits::max_total_decoded_len`], and [`CosError::Malformed`] for
    /// data that the filter cannot decode.
    pub fn decode_stream(&self, stream: &StreamRef) -> Result<Vec<u8>> {
        self.decode_in(stream, &mut Vec::new())
    }

    fn decode_in(&self, stream: &StreamRef, stack: &mut Vec<ObjRef>) -> Result<Vec<u8>> {
        let steps = stream::without_codec(self.filters(stream, stack)?)?;
        self.decode_steps(stream, &steps)
    }

    pub(crate) fn decode_to_codec(&self, stream: &StreamRef) -> Result<(Vec<u8>, Codec)> {
        let (steps, codec) = self.filters(stream, &mut Vec::new())?;
        Ok((self.decode_steps(stream, &steps)?, codec))
    }

    fn filters(&self, stream: &StreamRef, stack: &mut Vec<ObjRef>) -> Result<(Vec<Step>, Codec)> {
        let mut resolve = |object: &Object| match self.resolve_in(object, stack)?.1 {
            Indirect::Object(object) => Ok(object),
            Indirect::Stream(_) => Err(CosError::malformed(
                stream.data_offset,
                "a filter value is a stream",
            )),
        };
        stream::split_at_image_codec(&stream.dict, stream.data_offset, &mut resolve)
    }

    fn decode_steps(&self, stream: &StreamRef, steps: &[Step]) -> Result<Vec<u8>> {
        let (offset, len) = (stream.data_offset, stream.data_len);
        let decode =
            |limits: &CosLimits| stream::decode_data(self.source, offset, len, steps, limits);
        if steps.is_empty() && self.limits.policy == ParsePolicy::Strict {
            return decode(&self.limits);
        }
        self.decode_counted(Some(offset), decode)
    }

    /// Run each stream containing a Brotli stage, including Forms and metadata.
    /// Report failures by object and zero-based filter index without stopping at
    /// the first unreadable stream. The index excludes free and obsolete objects.
    pub fn inspect_brotli(&self, mut failed: impl FnMut(ObjRef, usize, CosError)) -> Result<()> {
        for (&num, entry) in self.index.iter() {
            self.limits.check()?;
            let XrefEntry::InUse { generation, .. } = *entry else {
                continue;
            };
            let object = ObjRef::new(num, generation);
            let Ok(Indirect::Stream(stream)) = self.get_object(object) else {
                continue;
            };
            let Ok((steps, _)) = self.filters(&stream, &mut Vec::new()) else {
                continue;
            };
            if steps.iter().any(Step::is_brotli) {
                let mut index = 0;
                let offset = stream.data_offset;
                let result = self.decode_counted(Some(offset), |limits| {
                    stream::decode_indexed(
                        self.source,
                        offset,
                        stream.data_len,
                        &steps,
                        limits,
                        &mut index,
                    )
                });
                if let Err(error) = result {
                    failed(object, index, error);
                }
            }
        }
        Ok(())
    }

    /// Returns the bytes that the filters of the cross-reference streams and
    /// of the read streams gave. Each stream counts one time. With
    /// [`ParsePolicy::Repair`], a stream without a filter also counts.
    pub fn decoded_len(&self) -> u64 {
        self.decoded().total
    }

    /// Lets the streams that are not decoded yet give at most `more` bytes
    /// together. The call can lower [`CosLimits::max_total_decoded_len`] but
    /// not raise it.
    pub fn limit_decoded_len(&mut self, more: u64) {
        let total = self.decoded_len().saturating_add(more);
        self.limits.max_total_decoded_len = self.limits.max_total_decoded_len.min(total);
    }

    fn decoded(&self) -> MutexGuard<'_, Decoded> {
        self.decoded.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns the bytes of object `num` in its object stream, or `None`
    /// when the object is not in an object stream. The object starts at the
    /// first byte, and other bytes can follow it.
    ///
    /// # Errors
    ///
    /// The errors of [`CosDoc::get_object`] and [`CosDoc::decode_stream`]
    /// for the object stream.
    pub fn compressed_bytes(&self, num: u32) -> Result<Option<impl AsRef<[u8]> + use<>>> {
        let Some(&XrefEntry::Compressed { stream, index }) = self.index.get(&num) else {
            return Ok(None);
        };
        let objstm = self.object_stream(stream, &mut vec![ObjRef::new(num, 0)])?;
        let range = objstm.range(num, index)?;
        Ok(Some(Member { objstm, range }))
    }

    pub(crate) fn decode_counted(
        &self,
        data_offset: Option<u64>,
        decode: impl FnOnce(&CosLimits) -> Result<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        let is_counted = |decoded: &Decoded| {
            data_offset.is_some_and(|offset| decoded.counted_offsets.contains(&offset))
        };
        let used = {
            let decoded = self.decoded();
            (!is_counted(&decoded)).then_some(decoded.total)
        };
        let Some(used) = used else {
            return decode(&self.limits);
        };
        let data = self.limits.decode_after(used, decode)?;
        let mut decoded = self.decoded();
        if !is_counted(&decoded) {
            let total = decoded.total + data.len() as u64;
            if total > self.limits.max_total_decoded_len {
                return Err(CosError::Limit(Limit::TotalDecodedLen));
            }
            decoded.total = total;
            decoded.counted_offsets.extend(data_offset);
        }
        Ok(data)
    }

    pub(crate) fn earlier_revisions(
        &self,
        mut visit: impl FnMut(&CosDoc<'_>, &CosSet<u32>) -> Result<()>,
    ) -> Result<()> {
        let mut index = CosMap::new();
        for revision in self.revisions.iter().skip(1).rev() {
            let Some(section) = Section::of(self.source, revision, &self.limits)? else {
                continue;
            };
            let entries = section.entries(self.limits.policy);
            let changed = entries.iter().map(|(num, _)| *num).collect();
            index.extend(entries.into_iter().rev());
            let chain = Chain {
                revisions: vec![revision.clone()],
                index,
            };
            let limits = self.limits.clone();
            let decoded = Arc::clone(&self.decoded);
            let doc = Self::with_chain(self.source, limits, self.version, chain, decoded);
            visit(&doc, &changed)?;
            index = doc.index;
        }
        Ok(())
    }

    /// Tells whether the index holds `r` at `offset`. A reference in an
    /// object of an earlier revision can name an object that a later
    /// revision replaced (ISO 32000-1, 7.5.6).
    pub(crate) fn is_current(&self, r: ObjRef, offset: u64) -> bool {
        self.index.get(&r.num)
            == Some(&XrefEntry::InUse {
                offset,
                generation: r.generation,
            })
    }

    fn load(&self, r: ObjRef, stack: &mut Vec<ObjRef>) -> Result<Indirect> {
        self.limits.check()?;
        if stack.contains(&r) {
            return Err(CosError::Cycle(r));
        }
        if stack.len() == self.limits.max_ref_depth {
            return Err(CosError::Limit(Limit::RefDepth));
        }
        stack.push(r);
        let any_generation = self.limits.policy == ParsePolicy::Repair;
        let found = match self.index.get(&r.num) {
            Some(&XrefEntry::InUse { offset, generation })
                if any_generation || generation == r.generation =>
            {
                self.load_at(r, offset, stack)
            }
            Some(&XrefEntry::Compressed { stream, index })
                if any_generation || r.generation == 0 =>
            {
                self.object_stream(stream, stack)
                    .and_then(|objstm| objstm.get(r.num, index, &self.limits))
                    .map(Indirect::Object)
            }
            _ => Ok(Indirect::Object(Object::Null)),
        };
        stack.pop();
        found
    }

    fn load_at(&self, r: ObjRef, offset: u64, stack: &mut Vec<ObjRef>) -> Result<Indirect> {
        let (found, object) = self.read_at(offset, stack)?;
        check_object(found, r, self.limits.policy, offset)?;
        Ok(object)
    }

    pub(crate) fn object_at(&self, offset: u64) -> Result<(ObjRef, Indirect)> {
        self.limits.check()?;
        self.read_at(offset, &mut Vec::new())
    }

    fn read_at(&self, offset: u64, stack: &mut Vec<ObjRef>) -> Result<(ObjRef, Indirect)> {
        let mut cur = Cursor::new(self.source, offset, &self.limits);
        let (found, parsed) = parse_indirect(&mut cur)?;
        let (dict, data_offset) = match parsed {
            Parsed::Object(object) => return Ok((found, Indirect::Object(object))),
            Parsed::Stream { dict, data_offset } => (dict, data_offset),
        };
        let declared = match dict.get(b"Length") {
            Some(Object::Int(len)) => Some(*len),
            Some(Object::Ref(len)) if self.is_current(found, offset) => {
                self.load(*len, stack)?.as_object().and_then(Object::as_int)
            }
            _ => None,
        };
        let data_len = stream::extent(self.source, data_offset, declared, &self.limits)?;
        let stream = StreamRef {
            dict,
            data_offset,
            data_len,
        };
        Ok((found, Indirect::Stream(stream)))
    }

    pub(crate) fn object_stream(&self, num: u32, stack: &mut Vec<ObjRef>) -> Result<Arc<ObjStm>> {
        if let Some(objstm) = self
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(num)
        {
            return Ok(objstm);
        }
        let Indirect::Stream(stream) = self.load(ObjRef::new(num, 0), stack)? else {
            return Err(CosError::malformed(
                0,
                "a compressed object names an object stream that is not a stream",
            ));
        };
        let data = self.decode_in(&stream, stack)?;
        let objstm = Arc::new(ObjStm::parse(
            data,
            &stream.dict,
            stream.data_offset,
            &self.limits,
        )?);
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .put(num, Arc::clone(&objstm));
        Ok(objstm)
    }
}

pub(crate) fn encrypts(trailer: &Dict) -> bool {
    trailer.get(b"Encrypt").is_some()
}

pub(crate) fn resolve_readable(doc: &CosDoc<'_>, value: Option<&Object>) -> Result<Option<Object>> {
    let Some(value) = value else {
        return Ok(None);
    };
    Ok(match skip_damage(doc.resolve(value))? {
        Some(Indirect::Object(object)) => Some(object),
        _ => None,
    })
}
