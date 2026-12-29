//! Compression for embedded data in Weavon build scripts.

#![forbid(unsafe_code)]

use std::io::{self, Write};
use std::num::NonZeroU64;

pub mod cli_spec;
mod lzma;
pub use lzma::lzma_compress;

/// Compresses a zlib stream. Release builds with `WEAVON_ZOPFLI=1` use fifteen
/// Zopfli iterations; source installs (`cargo install`) use `flate2` best so
/// build scripts stay fast when `zopfli` is compiled unoptimized.
pub fn zlib(raw: &[u8]) -> io::Result<Vec<u8>> {
    println!("cargo:rerun-if-env-changed=WEAVON_ZOPFLI");
    let use_zopfli = std::env::var("WEAVON_ZOPFLI")
        .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true"));
    if use_zopfli && std::env::var("OPT_LEVEL").is_ok_and(|level| level != "0") {
        let options = zopfli::Options {
            iteration_count: NonZeroU64::MIN.saturating_add(14),
            ..Default::default()
        };
        let mut out = Vec::new();
        zopfli::compress(options, zopfli::Format::Zlib, raw, &mut out)?;
        Ok(out)
    } else {
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        encoder.write_all(raw)?;
        encoder.finish()
    }
}

/// Compresses `raw` with BWT + MTF + bijective RLE0 (RUNA/RUNB) + order-0
/// adaptive range coding. Decoded by `weavon_core::decompress_bwt`.
pub fn bwt_compress(raw: &[u8]) -> io::Result<Vec<u8>> {
    let n = raw.len();
    let len_u32 = u32::try_from(n).map_err(io::Error::other)?;
    if n == 0 {
        return Ok(vec![0; 8]);
    }

    // 1. Cyclic BWT via O(n log n) radix-sort prefix doubling.
    let mut sa: Vec<usize> = (0..n).collect();
    let mut rank: Vec<usize> = raw.iter().map(|&b| usize::from(b)).collect();
    let mut tmp = vec![0usize; n];
    let mut sa_tmp = vec![0usize; n];
    let mut classes = 256usize;
    let mut k = 1usize;

    // Initial counting sort on single bytes.
    let mut cnt = vec![0usize; classes.max(n) + 1];
    for &r in &rank {
        cnt[r] += 1;
    }
    let mut sum = 0usize;
    for c in &mut cnt[..classes] {
        let v = *c;
        *c = sum;
        sum += v;
    }
    for (i, &r) in rank.iter().enumerate() {
        sa[cnt[r]] = i;
        cnt[r] += 1;
    }
    tmp[sa[0]] = 0;
    let mut num_classes = 1usize;
    for j in 1..n {
        if rank[sa[j]] != rank[sa[j - 1]] {
            num_classes += 1;
        }
        tmp[sa[j]] = num_classes - 1;
    }
    std::mem::swap(&mut rank, &mut tmp);
    classes = num_classes;

    while k < n && classes < n {
        // Shift indices by -k (mod n), already sorted by second key.
        for j in 0..n {
            let idx = sa[j];
            sa_tmp[j] = if idx >= k { idx - k } else { idx + n - k };
        }
        // Counting sort by first key `rank[sa_tmp[j]]`.
        cnt[..classes].fill(0);
        for &idx in &sa_tmp {
            cnt[rank[idx]] += 1;
        }
        let mut s = 0usize;
        for c in &mut cnt[..classes] {
            let v = *c;
            *c = s;
            s += v;
        }
        for &idx in &sa_tmp {
            let r = rank[idx];
            sa[cnt[r]] = idx;
            cnt[r] += 1;
        }
        tmp[sa[0]] = 0;
        let mut next_classes = 1usize;
        for j in 1..n {
            let prev = sa[j - 1];
            let cur = sa[j];
            let prev2 = (prev + k) % n;
            let cur2 = (cur + k) % n;
            if rank[prev] != rank[cur] || rank[prev2] != rank[cur2] {
                next_classes += 1;
            }
            tmp[cur] = next_classes - 1;
        }
        std::mem::swap(&mut rank, &mut tmp);
        classes = next_classes;
        k <<= 1;
    }

    let primary = sa
        .iter()
        .position(|&i| i == 0)
        .ok_or_else(|| io::Error::other("BWT missing primary index"))?;
    let primary_u32 = u32::try_from(primary).map_err(io::Error::other)?;
    let last: Vec<u8> = sa
        .iter()
        .map(|&i| raw[if i == 0 { n - 1 } else { i - 1 }])
        .collect();

    // 2. Presence bitmap + compact MTF alphabet.
    let mut bitmap = [0u8; 32];
    for &b in raw {
        bitmap[usize::from(b >> 3)] |= 1u8 << (b & 7);
    }
    let mut alpha = Vec::with_capacity(256);
    for b in 0u16..=255 {
        if (bitmap[usize::from(b >> 3)] & (1u8 << (b & 7))) != 0 {
            alpha.push(b as u8);
        }
    }

    // 3. MTF + bijective RUNA/RUNB RLE0.
    let mut syms: Vec<u16> = Vec::with_capacity(n);
    let mut zeros = 0usize;
    let flush_zeros = |zeros: &mut usize, syms: &mut Vec<u16>| {
        let mut z = *zeros;
        while z > 0 {
            z -= 1;
            syms.push((z & 1) as u16);
            z >>= 1;
        }
        *zeros = 0;
    };
    for &b in &last {
        let idx = alpha
            .iter()
            .position(|&x| x == b)
            .ok_or_else(|| io::Error::other("MTF missing byte"))?;
        if idx == 0 {
            zeros += 1;
        } else {
            flush_zeros(&mut zeros, &mut syms);
            syms.push((idx + 1) as u16);
            alpha.copy_within(0..idx, 1);
            alpha[0] = b;
        }
    }
    flush_zeros(&mut zeros, &mut syms);

    // 4. Order-0 adaptive carry-safe range encoder (step=8, rescale=16384).
    let alpha_sz = alpha.len() + 1;
    let mut freq = vec![1u16; alpha_sz];
    let mut tot = alpha_sz as u32;
    let mut low = 0u64;
    let mut range = 0xFFFF_FFFFu32;
    let mut cache = 0u8;
    let mut cache_size = 1u64;
    let mut coded = Vec::with_capacity(n / 2);

    let shift_low = |low: &mut u64, cache: &mut u8, cache_size: &mut u64, out: &mut Vec<u8>| {
        if (*low as u32) < 0xFF00_0000 || (*low >> 32) != 0 {
            let mut temp = *cache;
            let carry = (*low >> 32) as u8;
            loop {
                out.push(temp.wrapping_add(carry));
                temp = 0xFF;
                *cache_size -= 1;
                if *cache_size == 0 {
                    break;
                }
            }
            *cache = ((*low >> 24) & 0xFF) as u8;
        }
        *cache_size += 1;
        *low = ((*low as u32) << 8) as u64;
    };

    for &sym in &syms {
        let s = usize::from(sym);
        let mut cum = 0u32;
        for &f in &freq[..s] {
            cum += u32::from(f);
        }
        let f = u32::from(freq[s]);
        let step = range / tot;
        low += u64::from(step) * u64::from(cum);
        range = step * f;
        while range < (1 << 24) {
            range <<= 8;
            shift_low(&mut low, &mut cache, &mut cache_size, &mut coded);
        }
        freq[s] += 8;
        tot += 8;
        if tot >= 16384 {
            tot = 0;
            for v in &mut freq {
                *v = (*v + 1) >> 1;
                tot += u32::from(*v);
            }
        }
    }
    for _ in 0..5 {
        shift_low(&mut low, &mut cache, &mut cache_size, &mut coded);
    }

    let mut out = Vec::with_capacity(40 + coded.len());
    out.extend_from_slice(&len_u32.to_le_bytes());
    out.extend_from_slice(&primary_u32.to_le_bytes());
    out.extend_from_slice(&bitmap);
    if let Some(payload) = coded.get(1..) {
        out.extend_from_slice(payload);
    }
    Ok(out)
}
