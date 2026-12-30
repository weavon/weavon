use crate::{Format, Limit, MAX_DECODED, RedactVerifier, Result, Unsafe};
use alloc::string::String;
use weavon_base::{BoundedBuf, BoundedVec, Fuel, hash::Sha256};

pub(crate) struct Inventory {
    words: BoundedVec<[u8; 8]>,
    markers: BoundedVec<[u8; 32]>,
    digest: [u8; 32],
    hex: [u8; 64],
    size: usize,
    decoded: usize,
    pub(crate) case_name: String,
}

fn key(bytes: &[u8]) -> [u8; 8] {
    let mut key = [0; 8];
    let n = bytes.len().min(8);
    for i in 0..n {
        key[i] = bytes[i].to_ascii_lowercase();
    }
    key
}

fn contains(data: &[u8], pattern: &[u8]) -> bool {
    data.windows(pattern.len())
        .any(|s| s.eq_ignore_ascii_case(pattern))
}

fn is_chunk_sep(b: u8) -> bool {
    b.is_ascii_whitespace() || matches!(b, b'"' | b'\'' | b'<' | b'>' | b'(' | b')')
}

const MARKER_PREFIXES: &str =
    "/home/ /users/ /private/ /var/ /tmp/ /volumes/ /\x2f ~/ http:/\x2f https:/\x2f file:/\x2f";

fn is_marker(s: &[u8]) -> bool {
    if s.len() < 5 {
        return false;
    }
    if s.contains(&b'@') || s.windows(2).any(|w| w == b":\\") {
        return true;
    }
    for prefix in MARKER_PREFIXES.split_ascii_whitespace() {
        let p = prefix.as_bytes();
        if s.len() >= p.len() && s[..p.len()].eq_ignore_ascii_case(p) {
            return true;
        }
    }
    s.contains(&b'-')
        && s.iter()
            .all(|c| c.is_ascii_digit() || matches!(c, b'+' | b'-'))
}

fn fingerprint(s: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::new();
    let mut block = [0; 64];
    for chunk in s.chunks(block.len()) {
        let buf = &mut block[..chunk.len()];
        buf.copy_from_slice(chunk);
        buf.make_ascii_lowercase();
        hash.update(buf);
    }
    hash.finalize().into_bytes()
}

fn sort_fixed<const N: usize>(slice: &mut [[u8; N]]) {
    fn sift<const N: usize>(slice: &mut [[u8; N]], mut root: usize, end: usize) {
        while let Some(left) = root.checked_mul(2).and_then(|v| v.checked_add(1)) {
            if left >= end {
                break;
            }
            let right = left + 1;
            let child = if right < end && slice[left] < slice[right] {
                right
            } else {
                left
            };
            if slice[root] >= slice[child] {
                break;
            }
            slice.swap(root, child);
            root = child;
        }
    }
    let len = slice.len();
    for start in (0..len / 2).rev() {
        sift(slice, start, len);
    }
    for end in (1..len).rev() {
        slice.swap(0, end);
        sift(slice, 0, end);
    }
}

impl Inventory {
    pub(crate) fn new(source: &[u8], format: Format, f: &mut Fuel) -> Result<Self> {
        f.step(source.len())?;
        let ext = format.extension();
        let name_len = 5 + ext.len();
        f.reserve(64 + name_len)?;
        let digest = Sha256::digest(source).into_bytes();
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut hex = [0u8; 64];
        for (i, &b) in digest.iter().enumerate() {
            hex[i * 2] = HEX[usize::from(b >> 4)];
            hex[i * 2 + 1] = HEX[usize::from(b & 0x0f)];
        }
        let mut case_name = String::with_capacity(name_len);
        case_name.push_str("case.");
        case_name.push_str(ext);
        Ok(Self {
            words: BoundedVec::new(),
            markers: BoundedVec::new(),
            digest,
            hex,
            size: source.len(),
            decoded: 0,
            case_name,
        })
    }

    pub(crate) fn decode_cap(&self, f: &mut Fuel) -> Result<(Fuel, usize, usize)> {
        let bytes = MAX_DECODED - self.decoded;
        let steps = f.steps_left();
        let mut depth = 0;
        while depth < 64 && f.enter().is_ok() {
            depth += 1;
        }
        for _ in 0..depth {
            f.leave()?;
        }
        let cap_bytes = bytes.min(f.bytes_left());
        Ok((Fuel::new(cap_bytes, steps, depth), cap_bytes, steps))
    }

    pub(crate) fn decode_commit(
        &self,
        f: &mut Fuel,
        capped: Fuel,
        cap_bytes: usize,
        steps: usize,
    ) -> Result<()> {
        f.step(steps - capped.steps_left())?;
        f.reserve(cap_bytes - capped.bytes_left())?;
        Ok(())
    }

    pub(crate) fn decoded(&mut self, data: &[u8], f: &mut Fuel) -> Result<()> {
        self.decoded = self.decoded.checked_add(data.len()).ok_or(Limit)?;
        if self.decoded > MAX_DECODED {
            return Err(Limit);
        }
        self.collect_markers(data, f)
    }

    fn collect_markers(&mut self, data: &[u8], f: &mut Fuel) -> Result<()> {
        f.step(data.len())?;
        for s in data.split(|&b| is_chunk_sep(b)) {
            if is_marker(s) {
                self.markers.push(fingerprint(s), f)?;
            }
        }
        Ok(())
    }

    pub(crate) fn payload(&mut self, data: &[u8], f: &mut Fuel) -> Result<()> {
        self.collect_markers(data, f)?;
        for s in data.split(|&b| is_chunk_sep(b)) {
            if is_marker(s) {
                continue;
            }
            for word in s.split(|b| b.is_ascii() && !b.is_ascii_alphanumeric()) {
                if word.len() >= 5 {
                    for chunk in word.chunks(64) {
                        if chunk.len() >= 5 {
                            self.words.push(key(chunk), f)?;
                        }
                    }
                    if word.len() > 8 {
                        self.words.push(key(&word[word.len() - 8..]), f)?;
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn seal(&mut self, f: &mut Fuel) -> Result<()> {
        let n = self.words.len().saturating_add(self.markers.len());
        f.step(n.saturating_mul(32))?;
        sort_fixed(&mut self.words);
        sort_fixed(&mut self.markers);
        Ok(())
    }

    fn check(&self, data: &[u8], f: &mut Fuel) -> Result<()> {
        f.step(data.len().saturating_mul(8))?;
        if contains(data, &self.digest) || contains(data, &self.hex) {
            return Err(Unsafe);
        }
        for s in data.split(|&b| is_chunk_sep(b)) {
            if is_marker(s) && self.markers.binary_search(&fingerprint(s)).is_ok() {
                return Err(Unsafe);
            }
        }
        if !self.words.is_empty() {
            for i in 0..data.len().saturating_sub(4) {
                let k = key(&data[i..]);
                if self.words.binary_search(&k).is_ok() {
                    return Err(Unsafe);
                }
                for n in 5..8 {
                    if !k[n].is_ascii_alphanumeric() {
                        let mut short = k;
                        short[n..].fill(0);
                        if self.words.binary_search(&short).is_ok() {
                            return Err(Unsafe);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

pub(crate) struct Audit<'a> {
    inventory: &'a Inventory,
    verifier: &'a mut dyn RedactVerifier,
    joined: BoundedBuf,
}

impl<'a> Audit<'a> {
    pub(crate) fn new(inventory: &'a Inventory, verifier: &'a mut dyn RedactVerifier) -> Self {
        Self {
            inventory,
            verifier,
            joined: BoundedBuf::new(),
        }
    }
    pub(crate) fn syntax(&mut self, s: &str) -> Result<()> {
        match self.verifier.scan(s) {
            Ok(result) if result.count == 0 && result.matched_tokens == 0 => Ok(()),
            Err(Limit) => Err(Limit),
            _ => Err(Unsafe),
        }
    }
    pub(crate) fn field(&mut self, s: &str, f: &mut Fuel) -> Result<()> {
        if crate::pdf::parse_usize(s.as_bytes()).ok() == Some(self.inventory.size) {
            return Err(Unsafe);
        }
        self.inventory.check(s.as_bytes(), f)?;
        self.syntax(s)
    }
    pub(crate) fn text(&mut self, s: &str, f: &mut Fuel) -> Result<()> {
        self.field(s, f)?;
        self.joined.extend_from_slice(s.as_bytes(), f)?;
        Ok(())
    }
    pub(crate) fn finish(mut self, f: &mut Fuel) -> Result<()> {
        let joined = core::mem::take(&mut self.joined);
        self.field(core::str::from_utf8(&joined).map_err(|_| Unsafe)?, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_markers_do_not_match_a_shared_prefix() -> Result<()> {
        let mut f = Fuel::new(1 << 20, usize::MAX, 64);
        for prefix in [
            "/users/",
            "/tmp/",
            "/var/",
            "/volumes/",
            "/home/",
            "http:/\x2f",
            "https:/\x2f",
            "file:/\x2f",
        ] {
            let value = alloc::format!("{prefix}example.org/project-42");
            let other = alloc::format!("{prefix}example.org/project-43");
            let mut inventory = Inventory::new(value.as_bytes(), Format::Plain, &mut f)?;
            inventory.payload(value.as_bytes(), &mut f)?;
            inventory.seal(&mut f)?;
            assert_eq!(inventory.check(value.as_bytes(), &mut f), Err(Unsafe));
            inventory.check(other.as_bytes(), &mut f)?;
        }
        Ok(())
    }
}
