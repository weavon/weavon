use crate::{Codec, Limit, Result, Unsafe, tree::Output, zlib::encode_raw};
use alloc::vec::Vec;
use core::cmp::Ordering;
use weavon_base::{BoundedVec, Fuel};

pub(crate) fn cmp_ascii_icase(a: &str, b: &str) -> Ordering {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    let len = ab.len().min(bb.len());
    for i in 0..len {
        let ord = ab[i].to_ascii_lowercase().cmp(&bb[i].to_ascii_lowercase());
        if ord != Ordering::Equal {
            return ord;
        }
    }
    ab.len().cmp(&bb.len())
}

fn shared_header(method: u16, crc: u32, packed: u32, raw: u32, name_len: u16) -> [u8; 24] {
    let mut h = [0u8; 24];
    h[0] = 20;
    h[2..4].copy_from_slice(&0x0800u16.to_le_bytes());
    h[4..6].copy_from_slice(&method.to_le_bytes());
    h[6..10].copy_from_slice(&[0, 0, 33, 0]);
    h[10..14].copy_from_slice(&crc.to_le_bytes());
    h[14..18].copy_from_slice(&packed.to_le_bytes());
    h[18..22].copy_from_slice(&raw.to_le_bytes());
    h[22..24].copy_from_slice(&name_len.to_le_bytes());
    h
}

pub(crate) fn sort_by<T>(slice: &mut [T], mut cmp: impl FnMut(&T, &T) -> Ordering) {
    let len = slice.len();
    if len < 2 {
        return;
    }
    let mut sift = |slice: &mut [T], mut root: usize, end: usize| {
        while let Some(left) = root.checked_mul(2).and_then(|v| v.checked_add(1)) {
            if left >= end {
                break;
            }
            let right = left + 1;
            let child = if right < end && cmp(&slice[left], &slice[right]) == Ordering::Less {
                right
            } else {
                left
            };
            if cmp(&slice[root], &slice[child]) != Ordering::Less {
                break;
            }
            slice.swap(root, child);
            root = child;
        }
    };
    for start in (0..len / 2).rev() {
        sift(slice, start, len);
    }
    for end in (1..len).rev() {
        slice.swap(0, end);
        sift(slice, 0, end);
    }
}

pub(crate) fn sort_charged<T>(
    items: &mut [T],
    fuel: &mut Fuel,
    mut key_len: impl FnMut(&T) -> usize,
    cmp: impl FnMut(&T, &T) -> Ordering,
) -> Result<()> {
    if items.len() < 2 {
        return Ok(());
    }
    let rounds = items.len().ilog2() as usize + 1;
    for item in items.iter() {
        fuel.step(key_len(item).max(1).checked_mul(rounds).ok_or(Limit)?)?;
    }
    sort_by(items, cmp);
    Ok(())
}

#[inline(never)]
pub(crate) fn write_entries(
    entries: &mut [(&str, &[u8])],
    fuel: &mut Fuel,
    codec: &mut dyn Codec,
) -> Result<Vec<u8>> {
    let count = u16::try_from(entries.len()).map_err(|_| Limit)?;
    sort_charged(
        entries,
        fuel,
        |&(name, _)| name.len(),
        |a, b| cmp_ascii_icase(a.0, b.0),
    )?;
    for pair in entries.windows(2) {
        if cmp_ascii_icase(pair[0].0, pair[1].0) == Ordering::Equal {
            return Err(Unsafe);
        }
    }
    let mut meta: BoundedVec<usize> = BoundedVec::new();
    let mut out = Output::new(fuel);
    for &(name, data) in entries.iter() {
        let name_len = u16::try_from(name.len()).map_err(|_| Unsafe)?;
        let raw_len = u32::try_from(data.len()).map_err(|_| Limit)?;
        let offset = u32::try_from(out.bytes.len()).map_err(|_| Limit)?;
        codec.start_crc32();
        let crc = codec.crc32(data);
        let deflated = encode_raw(data, out.fuel, codec)?;
        let (method, payload): (u16, &[u8]) = if deflated.len() < data.len() {
            (8, &deflated)
        } else {
            (0, data)
        };
        let packed_len = u32::try_from(payload.len()).map_err(|_| Limit)?;
        let fields = shared_header(method, crc, packed_len, raw_len, name_len);
        out.raw(b"PK\x03\x04");
        out.raw(&fields);
        out.raw(&[0, 0]);
        out.push(name);
        out.raw(payload);
        for v in [
            offset as usize,
            usize::from(method),
            crc as usize,
            packed_len as usize,
            raw_len as usize,
        ] {
            meta.push(v, out.fuel)?;
        }
    }
    let cd_offset = u32::try_from(out.bytes.len()).map_err(|_| Limit)?;
    for (idx, &(name, _)) in entries.iter().enumerate() {
        let m = &meta[idx * 5..idx * 5 + 5];
        let fields = shared_header(
            m[1] as u16,
            m[2] as u32,
            m[3] as u32,
            m[4] as u32,
            name.len() as u16,
        );
        out.raw(b"PK\x01\x02\x2d\x00");
        out.raw(&fields);
        out.raw(&[0; 12]);
        out.raw(&(m[0] as u32).to_le_bytes());
        out.push(name);
    }
    let cd_len = u32::try_from(out.bytes.len() - cd_offset as usize).map_err(|_| Limit)?;
    out.raw(b"PK\x05\x06\0\0\0\0");
    out.raw(&count.to_le_bytes());
    out.raw(&count.to_le_bytes());
    out.raw(&cd_len.to_le_bytes());
    out.raw(&cd_offset.to_le_bytes());
    out.raw(&[0, 0]);
    out.finish()
}

pub(crate) fn write(
    name: &str,
    case: &[u8],
    manifest: &[u8],
    fuel: &mut Fuel,
    codec: &mut dyn Codec,
) -> Result<Vec<u8>> {
    let mut entries = [(name, case), ("report.json", manifest)];
    write_entries(&mut entries, fuel, codec)
}
