//! The parts of a ZIP package, backed by `weavon-opc-kernel`.

use std::borrow::Cow;

use flate2::{Crc, Decompress, FlushDecompress, Status};
use weavon_base::deflate::DeflateError;
use weavon_opc_kernel::{Codec, Error, Fuel, Progress, Session, zip::Index};

use crate::error::{Budget, InspectError};

#[derive(Default)]
struct ReadOnlyFlate {
    inflater: Option<Decompress>,
    crc: Crc,
}

const DEFLATE_FAULT: Error = Error::Deflate(DeflateError::Block);

impl Codec for ReadOnlyFlate {
    fn start_decode(&mut self, _length: u64) -> weavon_opc_kernel::Result<()> {
        match &mut self.inflater {
            Some(dec) => dec.reset(false),
            None => self.inflater = Some(Decompress::new(false)),
        }
        Ok(())
    }

    fn decode(
        &mut self,
        input: &[u8],
        _last: bool,
        output: &mut [u8],
        _fuel: &mut Fuel,
    ) -> weavon_opc_kernel::Result<Progress> {
        let dec = self.inflater.as_mut().ok_or(DEFLATE_FAULT)?;
        let before = (dec.total_in(), dec.total_out());
        let status = dec
            .decompress(input, output, FlushDecompress::None)
            .map_err(|_| DEFLATE_FAULT)?;
        let after = (dec.total_in(), dec.total_out());
        Ok(Progress {
            read: (after.0 - before.0) as usize,
            written: (after.1 - before.1) as usize,
            done: status == Status::StreamEnd,
        })
    }

    fn start_encode(&mut self) -> weavon_opc_kernel::Result<()> {
        Err(Error::UnsupportedZip)
    }

    fn encode(
        &mut self,
        _input: &[u8],
        _output: &mut [u8],
        _fuel: &mut Fuel,
    ) -> weavon_opc_kernel::Result<Progress> {
        Err(Error::UnsupportedZip)
    }

    fn start_crc32(&mut self) {
        self.crc.reset();
    }

    fn crc32(&mut self, data: &[u8]) -> u32 {
        self.crc.update(data);
        self.crc.sum()
    }
}

/// The parts of a package by name. Part names ignore the case of ASCII letters.
#[derive(Debug)]
pub(super) enum Package<'a> {
    Plain(Vec<(String, &'a [u8])>),
    Zip {
        index: Index<'a>,
        names: Vec<String>,
    },
}

impl<'a> Package<'a> {
    pub(super) fn from_parts(
        parts: impl IntoIterator<Item = (&'a str, &'a [u8])>,
        budget: &Budget,
    ) -> Result<Self, InspectError> {
        let mut entries: Vec<(String, &'a [u8])> = Vec::new();
        for (name, data) in parts {
            budget.item()?;
            let k = key(name);
            if entries.iter().any(|(existing, _)| *existing == k) {
                return Err(InspectError::Damaged("two parts have one name"));
            }
            entries.push((k, data));
        }
        Ok(Self::Plain(entries))
    }

    pub(super) fn open(bytes: &'a [u8], budget: &Budget) -> Result<Self, InspectError> {
        let fuel = Fuel::new(
            bytes.len().saturating_mul(4).max(1 << 20),
            bytes.len().saturating_mul(8).max(1 << 20),
            64,
        );
        let mut session = Session::new(fuel, ReadOnlyFlate::default());
        let index = Index::open(bytes, &mut session).map_err(map_zip_error)?;
        let mut names = Vec::with_capacity(index.len());
        for member in index.members() {
            budget.item()?;
            names.push(key(member.name()));
        }
        Ok(Self::Zip { index, names })
    }

    pub(super) fn names(&self) -> Vec<&str> {
        match self {
            Self::Plain(entries) => entries.iter().map(|(k, _)| k.as_str()).collect(),
            Self::Zip { names, .. } => names.iter().map(String::as_str).collect(),
        }
    }

    pub(super) fn read(
        &self,
        name: &str,
        budget: &Budget,
    ) -> Result<Option<Cow<'a, [u8]>>, InspectError> {
        match self {
            Self::Plain(entries) => {
                let target = key(name);
                match entries.iter().find(|(k, _)| *k == target) {
                    None => Ok(None),
                    Some((_, data)) => {
                        budget.scan(data.len())?;
                        Ok(Some(Cow::Borrowed(data)))
                    }
                }
            }
            Self::Zip { index, .. } => {
                let Some(member) = index.member(name.trim_start_matches('/')) else {
                    return Ok(None);
                };
                let packed = usize::try_from(member.compressed_len())
                    .map_err(|_| InspectError::OverLimit("searched bytes"))?;
                budget.scan(packed)?;
                let len = usize::try_from(member.len())
                    .map_err(|_| InspectError::OverLimit("expanded bytes"))?;
                if len > budget.expandable() {
                    return Err(InspectError::OverLimit("expanded bytes"));
                }
                let fuel = Fuel::new(
                    len.saturating_add(packed).saturating_add(128 << 10),
                    len.saturating_add(packed).saturating_mul(8).max(128 << 10),
                    64,
                );
                let mut session = Session::new(fuel, ReadOnlyFlate::default());
                let data = member.read(&mut session).map_err(|err| match err {
                    Error::Budget(_) => InspectError::OverLimit("expanded bytes"),
                    Error::Size | Error::Crc => {
                        InspectError::Damaged("the size or checksum of a ZIP entry")
                    }
                    _ => InspectError::Damaged("a compressed part"),
                })?;
                budget.expand(data.len())?;
                Ok(Some(Cow::Owned(data)))
            }
        }
    }
}

fn map_zip_error(error: Error) -> InspectError {
    match error {
        Error::Budget(_) => InspectError::OverLimit("items"),
        Error::DuplicateName => InspectError::Damaged("two ZIP entries have one name"),
        Error::UnsupportedZip => InspectError::Damaged("a ZIP entry is encrypted or not DEFLATE"),
        _ => InspectError::Damaged("the ZIP directory"),
    }
}

fn key(name: &str) -> String {
    name.trim_start_matches('/').to_ascii_lowercase()
}
