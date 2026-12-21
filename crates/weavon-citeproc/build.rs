//! Packs the source collation table into columns and compresses them with zlib.

use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::io;
use std::path::PathBuf;

#[path = "src/collate/implicit.rs"]
mod implicit;
#[allow(dead_code, reason = "only the parity test reads the classes")]
#[path = "src/collate/legacy.rs"]
mod legacy;

fn varint(out: &mut Vec<u8>, mut value: u32) {
    while value >= 128 {
        out.push(value as u8 | 128);
        value >>= 7;
    }
    out.push(value as u8);
}

fn signed_delta(out: &mut Vec<u8>, prev: &mut u32, value: u32, offset: u32) {
    let delta = i64::from(value) - i64::from(*prev);
    varint(out, ((delta << 1) ^ (delta >> 63)) as u32 + offset);
    *prev = value;
}

fn remove_computed_entries(source: &mut legacy::Legacy) {
    let weights: HashMap<&[u32], &[(u16, u16, u8)]> = source
        .entries
        .iter()
        .map(|entry| (entry.code_points.as_slice(), entry.weights.as_slice()))
        .collect();
    let discontiguous_match_starts: HashSet<u32> = source
        .entries
        .iter()
        .filter(|entry| entry.code_points.len() > 1)
        .filter_map(|entry| entry.code_points.first().copied())
        .collect();
    let computed: HashSet<u32> = source
        .decompositions
        .iter()
        .map(|&(cp, _)| cp)
        .filter(|cp| !discontiguous_match_starts.contains(cp))
        .filter(|&cp| {
            let mut sum = Vec::new();
            for part in source.full_decomposition(cp) {
                if let Some(elements) = weights.get([part].as_slice()) {
                    sum.extend_from_slice(elements);
                } else {
                    let [first, second] = implicit::implicit_primaries(part);
                    sum.extend([(first, 0x20, 2), (second, 0, 0)]);
                }
            }
            weights.get([cp].as_slice()) == Some(&sum.as_slice())
        })
        .collect();
    source
        .entries
        .retain(|entry| !matches!(entry.code_points[..], [cp] if computed.contains(&cp)));
}

fn pack(mut source: legacy::Legacy) -> Option<Vec<u8>> {
    remove_computed_entries(&mut source);
    // Sorting by sequence and element counts makes both columns more regular.
    source.entries.sort_by(|a, b| {
        (a.code_points.len(), a.weights.len(), &a.code_points).cmp(&(
            b.code_points.len(),
            b.weights.len(),
            &b.code_points,
        ))
    });
    let mut lengths = Vec::new();
    let mut starts = Vec::new();
    let mut tails = Vec::new();
    let mut primary = Vec::new();
    let mut secondary = Vec::new();
    let mut tertiary = Vec::new();
    let (mut prev_start, mut prev_primary) = (0, 0);
    for entry in source.entries {
        let (&start, tail) = entry.code_points.split_first()?;
        let cp_count = u8::try_from(entry.code_points.len()).ok()?;
        let weight_count = u8::try_from(entry.weights.len()).ok()?;
        if cp_count > 7 || weight_count > 31 {
            return None;
        }
        lengths.push((cp_count << 5) | weight_count);
        signed_delta(&mut starts, &mut prev_start, start, 0);
        for &cp in tail {
            varint(&mut tails, cp);
        }
        for (l1, l2, l3) in entry.weights {
            if l1 == 0 {
                primary.push(0);
            } else {
                signed_delta(&mut primary, &mut prev_primary, u32::from(l1), 1);
            }
            varint(&mut secondary, u32::from(l2));
            tertiary.push(l3);
        }
    }

    let mut packed = b"RDUCET3\0".to_vec();
    for column in [lengths, starts, tails, primary, secondary, tertiary] {
        packed.extend(u32::try_from(column.len()).ok()?.to_le_bytes());
        packed.extend(column);
    }
    Some(packed)
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=src/collate/ducet.bin");
    println!("cargo:rerun-if-changed=src/collate/legacy.rs");
    println!("cargo:rerun-if-changed=src/collate/implicit.rs");
    let manifest = env::var_os("CARGO_MANIFEST_DIR")
        .ok_or_else(|| io::Error::other("CARGO_MANIFEST_DIR is missing"))?;
    let data = fs::read(PathBuf::from(manifest).join("src/collate/ducet.bin"))?;
    let packed = legacy::read(&data)
        .and_then(pack)
        .ok_or_else(|| io::Error::other("Cannot pack the DUCET table"))?;
    let out = env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is missing"))?;
    fs::write(
        PathBuf::from(out).join("ducet.zlib"),
        weavon_buildutil::zlib(&packed)?,
    )
}
