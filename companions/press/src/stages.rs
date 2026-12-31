use crate::wire::{Error::*, *};
use weavon_base::{Fuel, hash::Sha256, json::JsonValue};
use weavon_brotli::{BrotliError as B, BrotliLimits, decode, decode_to};
use weavon_companion_ipc::records::{RecordLimits, decode_records};

impl From<B> for Error {
    fn from(e: B) -> Self {
        match e {
            B::InputLimit | B::WindowLimit | B::OutputLimit | B::Budget(_) | B::Writer => Limit,
            _ => Invalid,
        }
    }
}

pub(crate) fn one(bytes: &[u8], cap: u64, f: &mut Fuel) -> Result<Vec<u8>> {
    let mut limits = BrotliLimits::for_pdf(bytes.len(), bytes.len(), cap.min(16 << 20) as usize)?;
    limits.max_window_bits = 24;
    Ok(decode(bytes, limits, f)?)
}

/// Decode a sorted coded-stage suffix. Charge every use in the leading JSON array.
/// The output is the unique decoded suffix for a pdf.glyphs job.
/// The output of a stage gets at most half of the bytes left. The decoder gets the rest.
pub fn transcript(
    body: &[u8],
    suffix: u64,
    window: u8,
    remaining: u64,
    max_out: u64,
    f: &mut Fuel,
) -> Result<Vec<u8>> {
    check((10..=24).contains(&window))?;
    let limits = RecordLimits {
        max_record: 16 << 20,
        max_suffix: 256 << 20,
    };
    let payload = decode_records(body, suffix, limits, f)?;
    let plan = JsonValue::parse_bytes(payload.primary, f)?;
    let records = payload.records;
    check(!records.is_empty())?;
    f.reserve(records.len() * std::mem::size_of::<(usize, usize)>())?;
    let mut bounds = vec![(0usize, usize::MAX); records.len()];
    for site in items(plan.root())? {
        shape(site, 3)?;
        let key = digest(site, "key")?;
        f.step(records.len().ilog2() as usize + 1)?;
        let i = records
            .binary_search_by_key(&key, |r| r.key)
            .map_err(|_| Invalid)?;
        let original = usize::try_from(number(site, "original_len")?).map_err(|_| Limit)?;
        let cap = number(site, "decoded_cap")?.min(16 << 20) as usize;
        let limit = BrotliLimits::for_pdf(records[i].bytes.len(), original, cap)?;
        bounds[i].0 += 1;
        bounds[i].1 = bounds[i].1.min(limit.max_output_bytes);
    }
    let max_out = max_out.min(256 << 20) as usize;
    let mut space = max_out.checked_sub(36 * records.len()).ok_or(Limit)?;
    let mut left = remaining.min(256 << 20) as usize;
    let mut out = weavon_base::BoundedBuf::new();
    for (record, (uses, cap)) in records.iter().zip(bounds) {
        f.step(record.bytes.len())?;
        check(uses > 0 && Sha256::digest(record.bytes) == record.key)?;
        let mut limit = BrotliLimits::for_pdf(
            record.bytes.len(),
            record.bytes.len(),
            cap.min(space).min(left / uses),
        )?;
        limit.max_window_bits = window;
        out.extend_from_slice(record.key.as_bytes(), f)?;
        let offset = out.len();
        out.extend_from_slice(&[0; 4], f)?;
        let (bytes, steps) = (f.bytes_left(), f.steps_left());
        let mut sink = Fuel::new(limit.max_output_bytes.min(bytes / 2), 0, 0);
        let mut work = Fuel::new(bytes - sink.bytes_left(), steps, 0);
        let n = decode_to(record.bytes, limit, &mut work, |part| {
            out.extend_from_slice(part, &mut sink).map_err(B::Budget)
        })?;
        f.reserve(bytes - sink.bytes_left() - work.bytes_left())?;
        f.step(steps - work.steps_left())?;
        out[offset..offset + 4].copy_from_slice(&(n as u32).to_le_bytes());
        f.step(n * uses)?;
        left -= n * uses;
        space -= n;
    }
    Ok(out.into_vec())
}
