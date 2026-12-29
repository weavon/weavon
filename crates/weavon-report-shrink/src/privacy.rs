use crate::{Codec, Format, Limit, MAX_DECODED, RedactVerifier, Result, Unsafe};
use alloc::string::String;
use core::fmt::Write;
use weavon_base::{BoundedBuf, BoundedVec, Fuel, hash::Sha256};
use weavon_opc_kernel::Session;

pub(crate) struct Inventory {
    words: BoundedVec<[u8; 8]>,
    markers: BoundedVec<[u8; 32]>,
    digest: [u8; 32],
    hex: String,
    size: usize,
    decoded: usize,
    pub(crate) case_name: String,
}

fn key(bytes: &[u8]) -> [u8; 8] {
    let mut key = [0; 8];
    for (slot, &b) in key.iter_mut().zip(bytes) {
        *slot = b.to_ascii_lowercase();
    }
    key
}

fn contains(data: &[u8], pattern: &[u8]) -> bool {
    data.windows(pattern.len())
        .any(|s| s.eq_ignore_ascii_case(pattern))
}

fn chunks(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    data.split(|b| b.is_ascii_whitespace() || matches!(b, b'"' | b'\'' | b'<' | b'>' | b'(' | b')'))
}

fn is_marker(s: &[u8]) -> bool {
    s.len() >= 5
        && (s.contains(&b'@')
            || s.windows(2).any(|w| w == b":\\")
            || [
                b"/home/".as_slice(),
                b"/users/",
                b"/private/",
                b"/var/",
                b"/tmp/",
                b"/volumes/",
                b"/\x2f",
                b"~/",
                b"http:/\x2f",
                b"https:/\x2f",
                b"file:/\x2f",
            ]
            .iter()
            .any(|prefix| {
                s.get(..prefix.len())
                    .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
            })
            || s.iter()
                .all(|c| c.is_ascii_digit() || matches!(c, b'+' | b'-'))
                && s.contains(&b'-'))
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

trait SortSlice {
    fn sort_len(&self) -> usize;
    fn sort_less(&self, a: usize, b: usize) -> bool;
    fn sort_swap(&mut self, a: usize, b: usize);
}

struct ByteSlice<'a, const N: usize>(&'a mut [[u8; N]]);

impl<const N: usize> SortSlice for ByteSlice<'_, N> {
    fn sort_len(&self) -> usize {
        self.0.len()
    }
    fn sort_less(&self, a: usize, b: usize) -> bool {
        self.0[a] < self.0[b]
    }
    fn sort_swap(&mut self, a: usize, b: usize) {
        self.0.swap(a, b);
    }
}

fn heapsort(slice: &mut dyn SortSlice) {
    fn sift(slice: &mut dyn SortSlice, mut root: usize, end: usize) {
        while let Some(left) = root.checked_mul(2).and_then(|v| v.checked_add(1)) {
            if left >= end {
                break;
            }
            let right = left + 1;
            let child = if right < end && slice.sort_less(left, right) {
                right
            } else {
                left
            };
            if !slice.sort_less(root, child) {
                break;
            }
            slice.sort_swap(root, child);
            root = child;
        }
    }
    let len = slice.sort_len();
    for start in (0..len / 2).rev() {
        sift(slice, start, len);
    }
    for end in (1..len).rev() {
        slice.sort_swap(0, end);
        sift(slice, 0, end);
    }
}

impl Inventory {
    pub(crate) fn new(source: &[u8], format: Format, f: &mut Fuel) -> Result<Self> {
        f.step(source.len())?;
        let name_len = 5 + format.extension().len();
        f.reserve(64 + name_len)?;
        let digest = Sha256::digest(source);
        let mut hex = String::with_capacity(64);
        write!(hex, "{digest}")?;
        let mut case_name = String::with_capacity(name_len);
        write!(case_name, "case.{}", format.extension())?;
        Ok(Self {
            words: BoundedVec::new(),
            markers: BoundedVec::new(),
            digest: digest.into_bytes(),
            hex,
            size: source.len(),
            decoded: 0,
            case_name,
        })
    }

    pub(crate) fn decode<T>(
        &self,
        f: &mut Fuel,
        work: impl FnOnce(&mut Fuel) -> Result<T>,
    ) -> Result<T> {
        let bytes = MAX_DECODED - self.decoded;
        if f.bytes_left() <= bytes {
            return work(f);
        }
        let steps = f.steps_left();
        let mut depth = 0;
        while depth < 64 && f.enter().is_ok() {
            depth += 1;
        }
        for _ in 0..depth {
            f.leave()?;
        }
        let mut capped = Fuel::new(bytes, steps, depth);
        let result = work(&mut capped);
        f.step(steps - capped.steps_left())?;
        f.reserve(bytes - capped.bytes_left())?;
        result
    }

    pub(crate) fn decode_session<T>(
        &self,
        f: &mut Fuel,
        codec: &mut dyn Codec,
        work: impl FnOnce(&mut Session<'_>) -> weavon_opc_kernel::Result<T>,
    ) -> Result<T> {
        self.decode(f, |f| crate::with_session(f, codec, work))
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
        for marker in chunks(data).filter(|s| is_marker(s)) {
            self.markers.push(fingerprint(marker), f)?;
        }
        Ok(())
    }

    pub(crate) fn payload(&mut self, data: &[u8], f: &mut Fuel) -> Result<()> {
        self.collect_markers(data, f)?;
        for word in chunks(data)
            .filter(|s| !is_marker(s))
            .flat_map(|s| s.split(|b| b.is_ascii() && !b.is_ascii_alphanumeric()))
        {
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
        Ok(())
    }

    pub(crate) fn seal(&mut self, f: &mut Fuel) -> Result<()> {
        let n = self.words.len().saturating_add(self.markers.len());
        f.step(n.saturating_mul(32))?;
        heapsort(&mut ByteSlice(&mut self.words));
        heapsort(&mut ByteSlice(&mut self.markers));
        Ok(())
    }

    fn check(&self, data: &[u8], f: &mut Fuel) -> Result<()> {
        f.step(data.len().saturating_mul(8))?;
        if contains(data, &self.digest)
            || contains(data, self.hex.as_bytes())
            || chunks(data)
                .filter(|s| is_marker(s))
                .any(|s| self.markers.binary_search(&fingerprint(s)).is_ok())
        {
            return Err(Unsafe);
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
        if s.parse::<usize>().ok() == Some(self.inventory.size) {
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
