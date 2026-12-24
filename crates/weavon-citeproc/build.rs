//! Packs the collation tables into columns and compresses the columns.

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

fn root_entries(mut source: legacy::Legacy) -> Vec<legacy::Entry> {
    remove_computed_entries(&mut source);
    // Equal levels and rising primary weights compress better together.
    source.entries.sort_by_cached_key(|entry| {
        let single = match entry.weights[..] {
            [(l1, _, l3)] => Some((l1 == 0, l3)),
            _ => None,
        };
        (
            entry.code_points.len(),
            single.is_none(),
            single,
            entry.code_points.clone(),
        )
    });
    source.entries
}

fn push_column(packed: &mut Vec<u8>, column: &[u8]) -> Option<()> {
    packed.extend(u32::try_from(column.len()).ok()?.to_le_bytes());
    packed.extend(column);
    Some(())
}

fn push_entries(packed: &mut Vec<u8>, entries: Vec<legacy::Entry>) -> Option<()> {
    let mut lengths = Vec::new();
    let mut starts = Vec::new();
    let mut tails = Vec::new();
    let mut primary = Vec::new();
    let mut expanded = Vec::new();
    let mut secondary = Vec::new();
    let mut tertiary = Vec::new();
    let (mut prev_start, mut prev_primary) = (0, 0);
    for entry in entries {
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
            if weight_count > 1 {
                expanded.extend(l1.to_be_bytes());
            } else if l1 == 0 {
                primary.push(0);
            } else {
                signed_delta(&mut primary, &mut prev_primary, u32::from(l1), 1);
            }
            varint(&mut secondary, u32::from(l2));
            tertiary.push(l3);
        }
    }
    for column in [
        lengths, starts, tails, primary, expanded, secondary, tertiary,
    ] {
        push_column(packed, &column)?;
    }
    Some(())
}

fn tailored_entry(field: &str) -> Option<legacy::Entry> {
    let hex = |digits: &str| u32::from_str_radix(digits, 16).ok();
    let (sequence, elements) = field.split_once('=')?;
    let code_points = sequence.split(' ').map(hex).collect::<Option<_>>()?;
    let weights = elements
        .split(' ')
        .map(|element| {
            let mut levels = element.split('.').map(hex);
            Some((
                u16::try_from(levels.next()??).ok()?,
                u16::try_from(levels.next()??).ok()?,
                u8::try_from(levels.next()??).ok()?,
            ))
        })
        .collect::<Option<_>>()?;
    Some(legacy::Entry {
        code_points,
        weights,
    })
}

/// The first count is that of the root table. One count for each line of
/// `rules` follows.
fn pack(mut entries: Vec<legacy::Entry>, rules: &str) -> Option<Vec<u8>> {
    let (mut tags, mut counts) = (Vec::new(), Vec::new());
    varint(&mut counts, u32::try_from(entries.len()).ok()?);
    for line in rules.lines() {
        let mut fields = line.split('\t');
        tags.push(fields.next()?);
        let before = entries.len();
        for field in fields {
            entries.push(tailored_entry(field)?);
        }
        varint(&mut counts, u32::try_from(entries.len() - before).ok()?);
    }
    let mut packed = Vec::new();
    push_column(&mut packed, tags.join("\n").as_bytes())?;
    push_column(&mut packed, &counts)?;
    push_entries(&mut packed, entries)?;
    Some(packed)
}

fn main() -> io::Result<()> {
    for path in [
        "ducet.bin",
        "tailorings.tsv",
        "han",
        "legacy.rs",
        "implicit.rs",
    ] {
        println!("cargo:rerun-if-changed=src/collate/{path}");
    }
    let variable =
        |name| env::var_os(name).ok_or_else(|| io::Error::other(format!("{name} is missing")));
    let source = PathBuf::from(variable("CARGO_MANIFEST_DIR")?).join("src/collate");
    let out = PathBuf::from(variable("OUT_DIR")?);
    let rules = fs::read_to_string(source.join("tailorings.tsv"))?;
    let root = legacy::read(&fs::read(source.join("ducet.bin"))?).map(root_entries);
    let common = root
        .iter()
        .flatten()
        .filter(|entry| entry.code_points.iter().all(|&cp| implicit::is_common(cp)));
    let common = pack(common.cloned().collect(), "");
    let (common, tables) = common
        .zip(root.and_then(|root| pack(root, &rules)))
        .ok_or_else(|| io::Error::other("Cannot pack the collation tables"))?;
    fs::write(out.join("collation-common.bin"), common)?;
    fs::write(
        out.join("collation.lzma"),
        weavon_buildutil::lzma_compress(&tables)?,
    )?;
    if env::var_os("CARGO_FEATURE_CJK_COLLATIONS").is_some() {
        for order in ["big5han", "gb2312", "pinyin", "stroke", "zhuyin"] {
            let characters = fs::read_to_string(source.join(format!("han/{order}.txt")))?;
            fs::write(
                out.join(format!("{order}.lzma")),
                weavon_buildutil::lzma_compress(characters.replace('\n', "").as_bytes())?,
            )?;
        }
    }
    Ok(())
}
