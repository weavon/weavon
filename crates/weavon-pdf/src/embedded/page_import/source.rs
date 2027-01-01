use flate2::read::DeflateDecoder;
use weavon_archive::gather::one;

use weavon_cos::RawObject;
use weavon_cos::read::{ImportFault, import_value_at, into_raw_entries};

use super::*;

/// The largest number of cross-reference sections that the importer reads
/// through the `/Prev` chain.
const MAX_XREF_SECTIONS: usize = 64;

/// The importer never scans the bytes for object headers, which a stream can
/// contain. So damaged cross-reference data is an error.
pub(super) struct Source<'a> {
    data: &'a [u8],
    doc: CosDoc<'a>,
    charged: u64,
    pub(super) root: Obj,
    /// The decoded and copied bytes that the importer can still make.
    pub(super) budget: usize,
}

/// Returns the bytes from the `%PDF-` header, from which each offset counts.
pub(super) fn file_of(data: &[u8]) -> IResult<SliceSource<&[u8]>> {
    let base = find(&data[..data.len().min(1024)], b"%PDF-", 0)
        .ok_or_else(|| cold!("the input is not a PDF file"))?;
    Ok(SliceSource(data.get(base..).unwrap_or_default()))
}

impl From<CosError> for StrErr {
    #[cold]
    #[inline(never)]
    fn from(error: CosError) -> Self {
        match error {
            CosError::Malformed { reason, .. } => reason.into(),
            CosError::Encrypted => cold!("the file is encrypted").into(),
            CosError::Limit(Limit::DecodedLen | Limit::TotalDecodedLen) => {
                cold!("the streams of the page need too many bytes").into()
            }
            error => error.to_string().into(),
        }
    }
}

impl From<ImportFault> for StrErr {
    #[cold]
    #[inline(never)]
    fn from(error: ImportFault) -> Self {
        match error {
            ImportFault::EndObject => cold!("the file ends in an object").into(),
            ImportFault::EndString => cold!("the file ends in a string").into(),
            ImportFault::Depth => cold!("the objects nest too deeply").into(),
            ImportFault::Key => cold!("a dictionary key is not a name").into(),
            ImportFault::EndArray => cold!("the file ends in an array").into(),
            ImportFault::BadNumber(None) => "a bad number".into(),
            ImportFault::BadNumber(Some(at)) => say!("a bad number at byte {}", at).into(),
            ImportFault::Unexpected(at) => say!("an unexpected token at byte {}", at).into(),
            _ => "an invalid PDF object".into(),
        }
    }
}

impl From<RawObject> for Obj {
    fn from(value: RawObject) -> Self {
        match value {
            RawObject::Null => Self::Null,
            RawObject::Bool(value) => Self::Bool(value),
            RawObject::Number(number) => Self::Num(number.as_str().to_owned()),
            RawObject::Name(name) => Self::Name(name.into_bytes()),
            RawObject::String(string) => Self::Str(string.bytes),
            RawObject::Array(items) => Self::Array(items.into_iter().map(Self::from).collect()),
            RawObject::Dict(dict) => Self::Dict(
                into_raw_entries(dict)
                    .into_iter()
                    .map(|(name, value)| (name.into_bytes(), Self::from(value)))
                    .collect(),
            ),
            RawObject::Ref(reference) => Self::Ref(reference.num),
        }
    }
}

impl<'a> Source<'a> {
    pub(super) fn open(file: &'a SliceSource<&'a [u8]>, budget: usize) -> IResult<Self> {
        let limits = CosLimits {
            policy: ParsePolicy::Repair,
            max_revisions: MAX_XREF_SECTIONS,
            max_decoded_len: budget as u64,
            max_total_decoded_len: budget as u64,
            max_repair_len: 0,
            ..CosLimits::default()
        };
        let doc = CosDoc::open(file, limits)?;
        let root = doc
            .revisions()
            .iter()
            .find_map(|revision| revision.trailer.get_ref(b"Root"))
            .ok_or_else(|| cold!("the trailer has no /Root reference"))?;
        let mut source = Source {
            data: file.0,
            doc,
            charged: 0,
            root: Obj::Ref(root.num),
            budget,
        };
        source.charge_document()?;
        Ok(source)
    }

    /// Takes `bytes` from the budget.
    pub(super) fn charge(&mut self, bytes: usize) -> IResult<()> {
        self.budget = self
            .budget
            .checked_sub(bytes)
            .ok_or_else(|| cold!("the streams of the page need too many bytes"))?;
        Ok(())
    }

    fn charge_document(&mut self) -> IResult<()> {
        let decoded = self.doc.decoded_len();
        let new = decoded - std::mem::replace(&mut self.charged, decoded);
        self.charge(usize::try_from(new).unwrap_or(usize::MAX))
    }

    pub(super) fn contains(&self, number: u32) -> bool {
        matches!(
            self.doc.xref_entry(number),
            Some(XrefEntry::InUse { .. } | XrefEntry::Compressed { .. })
        )
    }

    pub(super) fn get(&mut self, number: u32) -> IResult<(Obj, Option<&'a [u8]>)> {
        self.read(number, 0)
    }

    fn read(&mut self, number: u32, length_depth: usize) -> IResult<(Obj, Option<&'a [u8]>)> {
        self.doc.limit_decoded_len(self.budget as u64);
        if let Some(bytes) = self.doc.compressed_bytes(number)? {
            self.charge_document()?;
            let (value, _) = import_value_at(bytes.as_ref(), 0, MAX_DEPTH)?;
            return Ok((value.into(), None));
        }
        let Some(XrefEntry::InUse { offset, .. }) = self.doc.xref_entry(number) else {
            return Err(say!("the object {} is missing", number).into());
        };
        let data = self.data;
        let mut lexer = lexer(data, usize::try_from(offset).unwrap_or(usize::MAX));
        let numbers = (next_token(&mut lexer)?, next_token(&mut lexer)?);
        if !matches!(numbers, (Some(Token::Int(found)), Some(Token::Int(_))) if found == i64::from(number))
            || !eat_prefix(&mut lexer, b"obj")
        {
            return Err(say!("the cross-reference offset {} has no object header", offset).into());
        }
        let (value, end) = import_value_at(data, lexer.pos, MAX_DEPTH)?;
        lexer.pos = end;
        let value = Obj::from(value);
        if !eat_prefix(&mut lexer, b"stream") {
            return Ok((value, None));
        }
        let mut start = lexer.pos;
        if data.get(start) == Some(&b'\r') {
            start += 1;
        }
        if data.get(start) == Some(&b'\n') {
            start += 1;
        }
        let length = match value.get("Length") {
            Some(Obj::Ref(target)) => {
                if length_depth >= 4 {
                    return Err(cold!("stream /Length indirection nests too deeply").into());
                }
                if !self.contains(*target) {
                    return Err(cold!("the stream length object is missing").into());
                }
                self.read(*target, length_depth + 1)?.0.number()
            }
            Some(other) => other.number(),
            None => None,
        };
        let length = length
            .filter(|length| *length >= 0.0 && length.fract() == 0.0)
            .ok_or_else(|| cold!("a stream has no valid /Length"))? as usize;
        let end = start
            .checked_add(length)
            .filter(|end| *end <= data.len())
            .ok_or_else(|| cold!("a stream runs past the end of the file"))?;
        let ends = data
            .get(end..)
            .unwrap_or_default()
            .iter()
            .position(|b| !is_white(*b))
            .is_some_and(|skip| {
                data.get(end + skip..)
                    .is_some_and(|s| s.starts_with(b"endstream"))
            });
        if !ends {
            return Err(cold!("a stream /Length does not end at endstream").into());
        }
        Ok((value, data.get(start..end)))
    }

    pub(super) fn resolve(&mut self, obj: &Obj) -> IResult<Obj> {
        match obj {
            Obj::Ref(number) => self.get(*number).map(|(value, _)| value),
            other => Ok(other.clone()),
        }
    }

    /// Decodes stream data with no filter or `/FlateDecode`. The budget
    /// pays for each output byte before the copy, also for a stream
    /// without a filter.
    #[inline(never)]
    pub(super) fn decode(&mut self, dict: &Obj, raw: &[u8]) -> IResult<Vec<u8>> {
        if dict
            .get("DecodeParms")
            .is_some_and(|parms| !matches!(parms, Obj::Null))
            && dict.get("Filter").is_some()
        {
            return Err(cold!("a stream uses decode parameters").into());
        }
        let filters: Vec<Obj> = match dict.get("Filter") {
            None | Some(Obj::Null) => Vec::new(),
            Some(Obj::Array(items)) => items.clone(),
            Some(other) => one(other.clone()),
        };
        if filters.is_empty() {
            self.charge(raw.len())?;
            return Ok(raw.to_vec());
        }
        let mut data = raw.to_vec();
        for filter in filters {
            if !(filter.is_name("FlateDecode") || filter.is_name("Fl")) {
                return Err(cold!("a stream uses a filter other than FlateDecode").into());
            }
            let mut out = Vec::new();
            let limit = self.budget as u64 + 1;
            let zlib = ZlibDecoder::new(data.as_slice())
                .take(limit)
                .read_to_end(&mut out);
            if let Err(error) = zlib
                && !(out.is_empty() && inflate_raw(&data, limit, &mut out))
            {
                return Err(say!("a stream does not decompress: {}", error).into());
            }
            self.charge(out.len())?;
            data = out;
        }
        Ok(data)
    }
}

/// Some writers leave out the zlib header. A checksum after the data shows
/// that the header is lost by damage, so that data is an error.
fn inflate_raw(data: &[u8], limit: u64, out: &mut Vec<u8>) -> bool {
    let mut decoder = DeflateDecoder::new(data);
    let read = decoder.by_ref().take(limit).read_to_end(out);
    let end = usize::try_from(decoder.total_in()).unwrap_or(usize::MAX);
    let rest = data.get(end..).unwrap_or_default();
    read.is_ok() && (out.len() as u64 == limit || rest.trim_ascii().is_empty())
}

#[cfg(test)]
mod tests;
