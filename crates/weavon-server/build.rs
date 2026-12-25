//! Packs `src/preview/client.js` and `cold!`/`say!` strings from `src/` into one
//! BWT-compressed blob decoded lazily at runtime via `weavon_core::decompress_bwt`.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

const MESSAGE_MACROS: [&str; 2] = ["cold!(", "say!("];
const SEPARATOR: char = '\u{c}';

fn main() -> io::Result<()> {
    let manifest = PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR")
            .ok_or_else(|| io::Error::other("CARGO_MANIFEST_DIR is missing"))?,
    );
    let out_dir = PathBuf::from(
        std::env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is missing"))?,
    );
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=src/preview/client.js");

    let client_js =
        std::fs::read_to_string(manifest.join("src/preview/client.js"))?.replace("\r\n", "\n");
    if client_js.contains(SEPARATOR) {
        return Err(io::Error::other("client.js must not contain U+000C"));
    }

    let mut texts = BTreeSet::new();
    collect_messages(&manifest, &manifest.join("src"), &mut texts)?;
    let messages: Vec<String> = texts.into_iter().collect();
    for msg in &messages {
        if msg.contains(SEPARATOR) {
            return Err(io::Error::other("cold message must not contain U+000C"));
        }
    }

    std::fs::write(out_dir.join("messages.rs"), format!("&{messages:?}"))?;
    let mut joined = String::with_capacity(client_js.len() + messages.len() * 64);
    joined.push_str(&client_js);
    for msg in &messages {
        joined.push(SEPARATOR);
        joined.push_str(msg);
    }
    let packed = pack_bwt(joined.as_bytes())?;
    std::fs::write(out_dir.join("server_cold.bwt"), packed)?;
    Ok(())
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn emit_rerun_path(manifest: &Path, path: &Path) {
    if let Ok(rel) = path.strip_prefix(manifest) {
        let norm = rel.to_string_lossy().replace('\\', "/");
        println!("cargo:rerun-if-changed={norm}");
    }
}

fn collect_messages(manifest: &Path, path: &Path, texts: &mut BTreeSet<String>) -> io::Result<()> {
    if path.is_dir() {
        emit_rerun_path(manifest, path);
        let mut entries: Vec<_> = std::fs::read_dir(path)?.collect::<io::Result<_>>()?;
        entries.sort_by_key(|entry| entry.path());
        for entry in entries {
            collect_messages(manifest, &entry.path(), texts)?;
        }
    } else if path.extension().is_some_and(|ext| ext == "rs") {
        emit_rerun_path(manifest, path);
        let source = std::fs::read_to_string(path)?.replace("\r\n", "\n");
        for name in MESSAGE_MACROS {
            let mut cursor = 0;
            while let Some(rel) = source[cursor..].find(name) {
                let start = cursor + rel;
                cursor = start + name.len();
                if start > 0 && is_ident_byte(source.as_bytes()[start - 1]) {
                    continue;
                }
                let after = source[cursor..].trim_start();
                if let Some(value) = parse_string_literal(after) {
                    texts.insert(value);
                }
            }
        }
    }
    Ok(())
}

fn parse_string_literal(input: &str) -> Option<String> {
    if let Some(rest) = input.strip_prefix('"') {
        return parse_cooked(rest);
    }
    if let Some(rest) = input.strip_prefix('r') {
        let hashes = rest.bytes().take_while(|&b| b == b'#').count();
        let after = rest.get(hashes..)?.strip_prefix('"')?;
        let mut closing = String::with_capacity(1 + hashes);
        closing.push('"');
        for _ in 0..hashes {
            closing.push('#');
        }
        let end = after.find(&closing)?;
        return Some(after[..end].to_owned());
    }
    None
}

fn parse_cooked(literal: &str) -> Option<String> {
    let mut value = String::new();
    let mut rest = literal.chars();
    loop {
        match rest.next()? {
            '"' => return Some(value),
            '\\' => match rest.next()? {
                'n' => value.push('\n'),
                'r' => value.push('\r'),
                't' => value.push('\t'),
                '0' => value.push('\0'),
                'x' => {
                    let digits: String = [rest.next()?, rest.next()?].into_iter().collect();
                    value.push(char::from(u8::from_str_radix(&digits, 16).ok()?));
                }
                '\n' => rest = rest.as_str().trim_start().chars(),
                same @ ('"' | '\\' | '\'') => value.push(same),
                _ => return None,
            },
            same => value.push(same),
        }
    }
}

/// Packs `raw` in the BWT + MTF + bijective RLE0 + adaptive range-coder wire
/// format decoded by `weavon_core::decompress_bwt`.
fn pack_bwt(raw: &[u8]) -> io::Result<Vec<u8>> {
    let len_u32 = u32::try_from(raw.len()).map_err(io::Error::other)?;
    if raw.is_empty() {
        return Ok(vec![0; 8]);
    }
    let (primary_u32, last) = bwt_transform(raw)?;
    let (bitmap, alpha_sz, syms) = mtf_rle0(raw, &last)?;
    let coded = range_encode(&syms, alpha_sz, raw.len() / 2);

    let mut out = Vec::with_capacity(40 + coded.len());
    out.extend_from_slice(&len_u32.to_le_bytes());
    out.extend_from_slice(&primary_u32.to_le_bytes());
    out.extend_from_slice(&bitmap);
    if let Some(payload) = coded.get(1..) {
        out.extend_from_slice(payload);
    }
    Ok(out)
}

fn bwt_transform(raw: &[u8]) -> io::Result<(u32, Vec<u8>)> {
    let n = raw.len();
    let mut sa: Vec<usize> = (0..n).collect();
    let mut rank: Vec<usize> = raw.iter().map(|&b| usize::from(b)).collect();
    let mut tmp = vec![0usize; n];
    let mut sa_tmp = vec![0usize; n];
    let mut classes = 256usize;
    let mut k = 1usize;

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
        for j in 0..n {
            let idx = sa[j];
            sa_tmp[j] = if idx >= k { idx - k } else { idx + n - k };
        }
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
    let last = sa
        .iter()
        .map(|&i| raw[if i == 0 { n - 1 } else { i - 1 }])
        .collect();
    Ok((primary_u32, last))
}

fn mtf_rle0(raw: &[u8], last: &[u8]) -> io::Result<([u8; 32], usize, Vec<u16>)> {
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

    let mut syms: Vec<u16> = Vec::with_capacity(last.len());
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
    for &b in last {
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
    Ok((bitmap, alpha.len() + 1, syms))
}

fn range_encode(syms: &[u16], alpha_sz: usize, reserve: usize) -> Vec<u8> {
    let mut freq = vec![1u16; alpha_sz];
    let mut tot = alpha_sz as u32;
    let mut low = 0u64;
    let mut range = 0xFFFF_FFFFu32;
    let mut cache = 0u8;
    let mut cache_size = 1u64;
    let mut coded = Vec::with_capacity(reserve);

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

    for &sym in syms {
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
    coded
}
