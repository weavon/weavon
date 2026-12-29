//! Digest-sorted suffixes. Record values borrow the frame body.

use crate::{Error, Result};
use alloc::vec::Vec;
use weavon_base::{
    Fuel, alloc_zeroed_bounded,
    hash::{Digest32, Sha256},
    json::{JsonKind, JsonValue},
    try_reserve_exact,
};

/// Bytes occupied by a digest and its little-endian length.
pub const RECORD_HEADER: usize = 36;
/// Maximum primary XML length in bytes.
pub const MAX_XML: u64 = 16 * 1024 * 1024;
/// Maximum combined PDF and transcript length in bytes.
pub const MAX_PDF_BODY: u64 = 256 * 1024 * 1024;

/// Bounds on a suffix and its entries.
#[derive(Debug, Clone, Copy)]
pub struct RecordLimits {
    /// Maximum value length in bytes.
    pub max_record: usize,
    /// Maximum combined length including record headers.
    pub max_suffix: usize,
}

/// One keyed value in a suffix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record<'a> {
    /// Digest of the member or coded input stage.
    pub key: Digest32,
    /// The original value bytes.
    pub bytes: &'a [u8],
}

/// The primary input and its indexed suffix.
#[derive(Debug)]
pub struct Payload<'a> {
    /// Payload before the suffix.
    pub primary: &'a [u8],
    /// Validated records in digest order.
    pub records: Vec<Record<'a>>,
}

fn check_key(previous: Option<Digest32>, key: Digest32) -> Result<()> {
    if let Some(prev) = previous {
        if prev == key {
            return Err(Error::DuplicateKey);
        }
        if prev > key {
            return Err(Error::OutOfOrder);
        }
    }
    Ok(())
}

/// Append sorted records and reject repeated keys.
pub fn encode_records(
    primary: &[u8],
    records: &[Record<'_>],
    limits: RecordLimits,
    max_body_grant: u64,
    fuel: &mut Fuel,
) -> Result<Vec<u8>> {
    let mut suffix = 0usize;
    let mut previous = None;
    fuel.step(records.len())?;
    for record in records {
        check_key(previous, record.key)?;
        previous = Some(record.key);
        if record.bytes.len() > limits.max_record || record.bytes.len() > u32::MAX as usize {
            return Err(Error::RecordLimit);
        }
        suffix = suffix
            .checked_add(RECORD_HEADER)
            .and_then(|n| n.checked_add(record.bytes.len()))
            .ok_or(Error::Overflow)?;
        if suffix > limits.max_suffix {
            return Err(Error::SuffixLimit);
        }
    }
    let total = primary.len().checked_add(suffix).ok_or(Error::Overflow)?;
    if total as u64 > max_body_grant {
        return Err(Error::BodyLimit);
    }
    fuel.step(total)?;
    let mut body = Vec::new();
    try_reserve_exact(&mut body, total, fuel)?;
    body.extend_from_slice(primary);
    for record in records {
        body.extend_from_slice(record.key.as_bytes());
        body.extend_from_slice(&(record.bytes.len() as u32).to_le_bytes());
        body.extend_from_slice(record.bytes);
    }
    Ok(body)
}

fn read_record(input: &[u8], cap: usize) -> Result<(Record<'_>, &[u8])> {
    let (key, rest) = input.split_first_chunk::<32>().ok_or(Error::Truncated)?;
    let (length, rest) = rest.split_first_chunk::<4>().ok_or(Error::Truncated)?;
    let n = u32::from_le_bytes(*length) as usize;
    if n > cap {
        return Err(Error::RecordLimit);
    }
    let (bytes, tail) = rest.split_at_checked(n).ok_or(Error::Truncated)?;
    Ok((
        Record {
            key: Digest32::from_bytes(*key),
            bytes,
        },
        tail,
    ))
}

/// Check the whole suffix before reserving space for its index.
pub fn decode_records<'a>(
    body: &'a [u8],
    suffix_bytes: u64,
    limits: RecordLimits,
    fuel: &mut Fuel,
) -> Result<Payload<'a>> {
    if suffix_bytes > limits.max_suffix as u64 {
        return Err(Error::SuffixLimit);
    }
    let n = suffix_bytes as usize;
    let (primary, suffix) = body.split_at(body.len().checked_sub(n).ok_or(Error::Truncated)?);
    fuel.step(n)?;
    let mut rest = suffix;
    let mut previous = None;
    let mut count = 0;
    while !rest.is_empty() {
        let (record, tail) = read_record(rest, limits.max_record)?;
        check_key(previous, record.key)?;
        previous = Some(record.key);
        count += 1;
        rest = tail;
    }
    fuel.step(count)?;
    let mut records = Vec::new();
    try_reserve_exact(&mut records, count, fuel)?;
    rest = suffix;
    while !rest.is_empty() {
        let (record, tail) = read_record(rest, limits.max_record)?;
        records.push(record);
        rest = tail;
    }
    Ok(Payload { primary, records })
}

/// A coded stage at a particular PDF use site.
#[derive(Debug, Clone, Copy)]
pub struct BrotliStage<'a> {
    /// The bytes before decoding.
    pub coded: &'a [u8],
    /// Maximum decoded length at this use site.
    pub decoded_cap: usize,
    /// Supply the independent decoder's output during replay.
    pub regenerated: Option<&'a [u8]>,
}

fn lookup(records: &[Record<'_>], key: Digest32, fuel: &mut Fuel) -> Result<usize> {
    fuel.step(records.len().max(1).ilog2() as usize + 1)?;
    records
        .binary_search_by_key(&key, |r| r.key)
        .map_err(|_| Error::MissingRecord)
}

/// Pass the stages identified by the PDF reader, including repeated uses.
pub fn verify_pdf_glyphs<'a>(
    body: &'a [u8],
    transcript_bytes: u64,
    limits: RecordLimits,
    stages: &[BrotliStage<'_>],
    fuel: &mut Fuel,
) -> Result<Payload<'a>> {
    if body.len() as u64 > MAX_PDF_BODY {
        return Err(Error::BodyLimit);
    }
    let payload = decode_records(body, transcript_bytes, limits, fuel)?;
    fuel.step(payload.records.len())?;
    let mut seen = alloc_zeroed_bounded(payload.records.len(), fuel)?;
    let mut missing = false;
    for stage in stages {
        fuel.step(stage.coded.len())?;
        let key = Sha256::digest(stage.coded);
        let index = match lookup(&payload.records, key, fuel) {
            Ok(index) => index,
            Err(Error::MissingRecord) => {
                missing = true;
                continue;
            }
            Err(e) => return Err(e),
        };
        let decoded = payload.records[index].bytes;
        if decoded.len() > stage.decoded_cap {
            return Err(Error::DecodedLimit);
        }
        if let Some(regenerated) = stage.regenerated {
            fuel.step(decoded.len())?;
            if decoded != regenerated {
                return Err(Error::ReplayMismatch);
            }
        }
        seen[index] = 1;
    }
    if seen.contains(&0) {
        return Err(Error::ForeignRecord);
    }
    if missing {
        return Err(Error::MissingRecord);
    }
    Ok(payload)
}

/// Closure identity stated in a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvoiceMeta<'a> {
    /// The selected invoice profile.
    pub scenario: &'a str,
    /// Digest of the closure manifest.
    pub closure_sha256: Digest32,
    /// Combined record length in the job.
    pub closure_bytes: u64,
}

/// Values from the signed descriptor, supplied separately from the frame.
#[derive(Debug, Clone, Copy)]
pub struct InvoiceDescriptor<'a> {
    /// The selected invoice profile.
    pub scenario: &'a str,
    /// Digest of the closure manifest.
    pub closure_sha256: Digest32,
    /// Signed length of the closure records.
    pub declared_closure_bytes: u64,
}

impl InvoiceDescriptor<'_> {
    /// Cap the combined XML and record size before reading.
    pub fn body_grant(self, host_grant: u64) -> Result<u64> {
        let limit = MAX_XML
            .checked_add(self.declared_closure_bytes)
            .ok_or(Error::Overflow)?;
        Ok(limit.min(host_grant))
    }
}

/// A document and its verified in-memory rule set.
#[derive(Debug)]
pub struct InvoiceXml<'a> {
    /// Primary invoice bytes.
    pub xml: &'a [u8],
    manifest: JsonValue,
    /// Validated records in digest order.
    records: Vec<Record<'a>>,
}

impl<'a> InvoiceXml<'a> {
    /// Resolve a declared file without filesystem access.
    pub fn member(&self, name: &str) -> Option<&'a [u8]> {
        let JsonKind::String(hex) = self.manifest.root().get(name)?.kind() else {
            return None;
        };
        let key = Digest32::from_hex(hex).ok()?;
        let index = self.records.binary_search_by_key(&key, |r| r.key).ok()?;
        Some(self.records[index].bytes)
    }
}

pub(crate) fn check_name(name: &str) -> Result<()> {
    if name.contains(['\\', ':'])
        || name.chars().any(char::is_control)
        || name.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(Error::InvalidName);
    }
    Ok(())
}

/// Bind each member to the signed manifest and reject extra records.
pub fn verify_invoice_xml<'a>(
    body: &'a [u8],
    meta: InvoiceMeta<'_>,
    descriptor: InvoiceDescriptor<'_>,
    limits: RecordLimits,
    fuel: &mut Fuel,
) -> Result<InvoiceXml<'a>> {
    if meta.closure_sha256 != descriptor.closure_sha256
        || meta.closure_bytes != descriptor.declared_closure_bytes
        || meta.scenario != descriptor.scenario
    {
        return Err(Error::DescriptorMismatch);
    }
    check_name(meta.scenario)?;
    if body.len() as u64 > descriptor.body_grant(u64::MAX)? {
        return Err(Error::BodyLimit);
    }
    let Payload {
        primary: xml,
        records,
    } = decode_records(body, meta.closure_bytes, limits, fuel)?;
    let manifest_index = lookup(&records, descriptor.closure_sha256, fuel)?;
    for record in &records {
        fuel.step(record.bytes.len())?;
        if Sha256::digest(record.bytes) != record.key {
            return Err(Error::DigestMismatch);
        }
    }
    let manifest = JsonValue::parse_bytes(records[manifest_index].bytes, fuel)?;
    let JsonKind::Object(count @ 1..) = manifest.root().kind() else {
        return Err(Error::InvalidManifest);
    };
    fuel.step(records.len())?;
    let mut seen = alloc_zeroed_bounded(records.len(), fuel)?;
    seen[manifest_index] = 1;
    for i in 0..count {
        let (name, value) = manifest.root().field(i).ok_or(Error::InvalidManifest)?;
        check_name(name)?;
        let JsonKind::String(hex) = value.kind() else {
            return Err(Error::InvalidManifest);
        };
        let key = Digest32::from_hex(hex).map_err(|_| Error::InvalidManifest)?;
        if key == descriptor.closure_sha256 {
            return Err(Error::InvalidManifest);
        }
        seen[lookup(&records, key, fuel)?] = 1;
    }
    if seen.contains(&0) {
        return Err(Error::ForeignRecord);
    }
    Ok(InvoiceXml {
        xml,
        manifest,
        records,
    })
}
