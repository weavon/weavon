use crate::{BoundedBuf, Entropy, Error, Fuel, scoped};
use alloc::{vec, vec::Vec};
mod field;
mod hash;
binary_protocol!();
use field::{D, F};
use hash::{Coins, Hash, tagged};
type Base = u16;
const L: usize = 3;
const LIMB: usize = 2;
const PACK: usize = 16;
const Q: usize = 220;
const LENGTH: usize = 65536;
const DIMENSION: usize = 17408;
const FOLDS: usize = 2;
const STRIPES: usize = 32;
fn query(c: &mut Coins) -> usize {
    c.word() as usize
}
type Result<T> = core::result::Result<T, &'static str>;
fn put(out: &mut Vec<u8>, slice: &[u16]) {
    for x in slice {
        out.extend_from_slice(&x.to_le_bytes());
    }
}
fn put_fields(out: &mut Vec<u8>, a: &[F]) {
    for x in a {
        put(out, &x.0);
    }
}
fn take<'a>(input: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (v, rest) = input.split_at_checked(n).ok_or("short proof")?;
    *input = rest;
    Ok(v)
}
fn fields(input: &mut &[u8], n: usize) -> Result<Vec<F>> {
    Ok(take(input, 2 * n * D)?
        .as_chunks::<{ 2 * D }>()
        .0
        .iter()
        .map(|v| {
            F(core::array::from_fn(|i| {
                u16::from_le_bytes([v[i * 2], v[i * 2 + 1]])
            }))
        })
        .collect())
}
struct Noise<'a> {
    rng: &'a mut dyn Entropy,
    f: &'a mut Fuel,
}
impl Noise<'_> {
    fn bytes(&mut self, n: usize) -> crate::Result<Vec<u8>> {
        let mut v = weavon_base::alloc_zeroed_bounded(n, self.f)?;
        self.f.step(n)?;
        self.rng.fill(&mut v, self.f)?;
        Ok(v)
    }
}
use circuit::{Reveal, Row};
use code::Code;
use sum::Chunk;
pub const RELATION_ID: &str = "control.sha_chain.w12bf176";
const CAP: usize = 8190;
const HEADER: &[u8; 8] = b"W12BF176";
#[derive(Clone)]
pub struct Public {
    pub byte_len: usize,
    pub mask_bitmap: Vec<u8>,
    pub revealed_bytes: Vec<u8>,
    pub sha256_digest: Hash,
}
fn selected(n: usize, bitmap: &[u8]) -> Result<usize> {
    if n > usize::MAX / 8
        || bitmap.len() != n.div_ceil(8)
        || (!n.is_multiple_of(8) && bitmap[n / 8] >> (n % 8) != 0)
    {
        return Err("bitmap");
    }
    Ok(bitmap.iter().map(|b| b.count_ones() as usize).sum())
}
impl Public {
    pub fn new(bytes: &[u8], mask: Vec<u8>, f: &mut Fuel) -> crate::Result<Self> {
        scoped(f, |f| {
            f.step(bytes.len())?;
            let n = selected(bytes.len(), &mask).map_err(Error::Control)?;
            let mut revealed_bytes = Vec::new();
            weavon_base::try_reserve_exact(&mut revealed_bytes, n, f)?;
            revealed_bytes.extend(
                bytes
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &b)| (mask[i / 8] >> (i % 8) & 1 == 1).then_some(b)),
            );
            Ok(Self {
                byte_len: bytes.len(),
                mask_bitmap: mask,
                revealed_bytes,
                sha256_digest: hash::sha(bytes),
            })
        })
    }
    fn check(&self) -> Result<()> {
        if selected(self.byte_len, &self.mask_bitmap)? != self.revealed_bytes.len() {
            return Err("reveal count");
        }
        Ok(())
    }
    fn streams(&self) -> Streams<'_> {
        Streams {
            byte_len: self.byte_len,
            sha256_digest: self.sha256_digest,
            bitmap: &self.mask_bitmap,
            values: &self.revealed_bytes,
        }
    }
    pub fn blocks(&self) -> usize {
        self.byte_len.saturating_add(9).div_ceil(64)
    }
}
struct Streams<'a> {
    byte_len: usize,
    sha256_digest: Hash,
    bitmap: &'a [u8],
    values: &'a [u8],
}
impl Streams<'_> {
    fn page(&mut self, start: usize) -> Result<Public> {
        let begin = (start * 64).min(self.byte_len);
        let len = (self.byte_len - begin).min(CAP * 64);
        let bitmap = take(&mut self.bitmap, len.div_ceil(8))?.to_vec();
        let values = take(&mut self.values, selected(len, &bitmap)?)?.to_vec();
        Ok(Public {
            byte_len: len,
            mask_bitmap: bitmap,
            revealed_bytes: values,
            sha256_digest: self.sha256_digest,
        })
    }
    fn seed(&self, page: &Public) -> Hash {
        tagged(
            10,
            &[
                HEADER,
                &(self.byte_len as u64).to_be_bytes(),
                &hash::sha(&page.mask_bitmap),
                &hash::sha(&page.revealed_bytes),
                &self.sha256_digest,
            ],
        )
    }
    pub fn blocks(&self) -> usize {
        (self.byte_len + 9).div_ceil(64)
    }
    fn pad(&self, i: usize) -> u8 {
        let end = self.blocks() * 64;
        if i == self.byte_len {
            128
        } else if i >= end - 8 {
            ((self.byte_len as u64) * 8).to_be_bytes()[i - (end - 8)]
        } else {
            0
        }
    }
    fn context(
        &self,
        start: usize,
        page: &Public,
        left: Option<Hash>,
        right: Option<Hash>,
    ) -> Chunk {
        let count = (self.blocks() - start).min(CAP);
        let mut reveal = Vec::new();
        let mut revealed = 0;
        for k in start..start + count {
            let mut mask = [0; 64];
            let mut known = [0; 64];
            for j in 0..64 {
                let i = k * 64 + j;
                if i >= self.byte_len {
                    mask[j] = 255;
                    known[j] = self.pad(i);
                } else if page.mask_bitmap[i / 8 - start * 8] >> (i % 8) & 1 == 1 {
                    mask[j] = 255;
                    known[j] = page.revealed_bytes[revealed];
                    revealed += 1;
                }
            }
            reveal.push(Reveal::new(&mask, &known));
        }
        for _ in [left, right].into_iter().flatten() {
            let mut mask = [0; 64];
            mask[55..].fill(255);
            reveal.push(Reveal::new(&mask, &bridge_padding()));
        }
        reveal.resize(
            reveal.len().next_power_of_two().max(2 * sum::TILE),
            Reveal::new(&[0; 64], &[0; 64]),
        );
        Chunk {
            count,
            reveal,
            left,
            right,
            digest: self.sha256_digest,
        }
    }
}
fn bridge_padding() -> [u8; 64] {
    let mut b = [0; 64];
    b[55] = 128;
    b[56..].copy_from_slice(&440u64.to_be_bytes());
    b
}
fn bridge(s: [u32; 8], salt: [u8; 23]) -> [u8; 64] {
    let mut b = bridge_padding();
    b[..32].copy_from_slice(&hash::bytes(s));
    b[32..55].copy_from_slice(&salt);
    b
}
fn bind(seed: Hash, start: usize, c: &Chunk, root: Hash) -> Hash {
    tagged(
        11,
        &[
            &seed,
            &(start as u64).to_be_bytes(),
            &c.left.unwrap_or_default(),
            &c.right.unwrap_or_default(),
            &root,
        ],
    )
}
#[derive(Copy, Clone, PartialEq)]
enum Mode {
    Honest,
    #[cfg(test)]
    Unchecked,
    #[cfg(test)]
    Flip,
    #[cfg(test)]
    Restart,
    #[cfg(test)]
    Padding(usize),
    #[cfg(test)]
    BadRing,
    #[cfg(test)]
    BadColumn,
    #[cfg(test)]
    BadFold,
    #[cfg(test)]
    BadDegree,
}

fn charge(p: &Public, proving: bool, f: &mut Fuel) -> crate::Result<()> {
    f.step(p.mask_bitmap.len())?;
    p.check().map_err(Error::Control)?;
    for start in (0..p.blocks()).step_by(CAP) {
        let h = (CAP.min(p.blocks() - start) + 2)
            .next_power_of_two()
            .max(128);
        let (bytes, steps) = if proving {
            (192_000_000 + 100_000 * h, 600_000_000 + 400_000 * h)
        } else {
            (32_000_000, 60_000_000)
        };
        f.reserve(bytes)?;
        f.step(steps)?;
    }
    Ok(())
}
pub fn prove_sha_chain(
    p: &Public,
    private: &[u8],
    rng: &mut dyn Entropy,
    f: &mut Fuel,
) -> crate::Result<BoundedBuf> {
    scoped(f, |f| {
        charge(p, true, f)?;
        let bytes = generate(p, private, Mode::Honest, rng, f)?;
        let mut out = BoundedBuf::new();
        out.extend_from_slice(&bytes, f)?;
        Ok(out)
    })
}
fn generate(
    public: &Public,
    mut private: &[u8],
    mode: Mode,
    rng: &mut dyn Entropy,
    f: &mut Fuel,
) -> crate::Result<Vec<u8>> {
    let mut p = public.streams();
    if private.len() != p.byte_len {
        return Err(Error::Control("length"));
    }
    let mut random_source = Noise { rng, f };
    let mut dst = HEADER.to_vec();
    let mut state = hash::IV;
    let mut left = None;
    let code = Code::new();
    for start in (0..p.blocks()).step_by(CAP) {
        let count = CAP.min(p.blocks() - start);
        let page = p.page(start).map_err(Error::Control)?;
        let seed = p.seed(&page);
        let bytes = take(&mut private, page.byte_len).map_err(Error::Control)?;
        if mode == Mode::Honest {
            let selected = bytes
                .iter()
                .enumerate()
                .filter_map(|(i, b)| (page.mask_bitmap[i / 8] >> (i % 8) & 1 != 0).then_some(b));
            if !selected.eq(&page.revealed_bytes) {
                return Err(Error::Control("reveal"));
            }
        }
        let mut rows: Vec<Row> =
            Vec::with_capacity((count + 2).next_power_of_two().max(2 * sum::TILE));
        #[cfg(test)]
        if mode == Mode::Restart && start == CAP {
            state = hash::IV;
        }
        for k in start..start + count {
            let block: [u8; 64] = core::array::from_fn(|j| {
                let i = 64 * k + j;
                if i < p.byte_len {
                    bytes[i - start * 64]
                } else {
                    #[cfg(test)]
                    if let Mode::Padding(bit) = mode
                        && i - p.byte_len == bit / 8
                    {
                        return p.pad(i) ^ (128 >> (bit % 8));
                    }
                    p.pad(i)
                }
            });
            #[cfg(test)]
            let flip = mode == Mode::Flip && k == 8192;
            #[cfg(not(test))]
            let flip = false;
            let (row, y) = circuit::trace(state, &block, flip);
            rows.push(row);
            state = y;
        }
        if mode == Mode::Honest
            && start + count == p.blocks()
            && hash::bytes(state) != p.sha256_digest
        {
            return Err(Error::Control("digest"));
        }
        let right = if start + count < p.blocks() {
            let salt = random_source
                .bytes(23)?
                .try_into()
                .map_err(|_| Error::Proof)?;
            let b = bridge(state, salt);
            Some((hash::sha(&b[..55]), b))
        } else {
            None
        };
        for (_, b) in [left, right].into_iter().flatten() {
            rows.push(circuit::trace(hash::IV, &b, false).0);
        }
        let c = p.context(start, &page, left.map(|a| a.0), right.map(|a| a.0));
        let h = c.reveal.len();
        rows.resize(h, circuit::trace(hash::IV, &[0; 64], false).0);
        let commit = pcs::Commitment::build(&rows, &code, mode, &mut random_source)?;
        let mut frame = Vec::with_capacity(32 + pcs::size(h) + sum::size(h));
        if let Some(d) = c.right {
            frame.extend_from_slice(&d);
        }
        frame.extend_from_slice(&commit.root());
        let (challenge, point, wires) = sum::prove(
            bind(seed, start, &c, commit.root()),
            &mut frame,
            &c,
            &rows,
            &commit,
        )
        .map_err(Error::Control)?;
        commit
            .open(&mut frame, challenge, &point, &wires, &code)
            .map_err(Error::Control)?;
        if frame.len() != pcs::size(h) + sum::size(h) + usize::from(right.is_some()) * 32 {
            return Err(Error::Control("frame size"));
        }

        dst.extend_from_slice(&frame);
        left = right;
    }
    Ok(dst)
}
pub fn verify_sha_chain(p: &Public, proof: &[u8], f: &mut Fuel) -> crate::Result<()> {
    scoped(f, |f| {
        charge(p, false, f)?;
        verify_reader(p, proof).map_err(Error::Control)
    })
}
fn verify_reader(public: &Public, mut src: &[u8]) -> Result<()> {
    let mut p = public.streams();
    if take(&mut src, 8)? != HEADER {
        return Err("header");
    }
    let code = Code::new();
    let mut left = None;
    for start in (0..p.blocks()).step_by(CAP) {
        let page = p.page(start)?;
        let seed = p.seed(&page);
        let right = if p.blocks() - start > CAP {
            let mut d = [0; 32];
            d.copy_from_slice(take(&mut src, 32)?);
            Some(d)
        } else {
            None
        };
        let c = p.context(start, &page, left, right);
        let h = c.reveal.len();
        let mut input = take(&mut src, pcs::size(h) + sum::size(h)).map_err(|_| "short frame")?;
        let root = take(&mut input, 32)?.try_into().map_err(|_| "root")?;
        sum::verify(bind(seed, start, &c, root), &c, root, &mut input, &code)?;
        if !input.is_empty() {
            return Err("unconsumed frame");
        }
        left = right;
    }

    if !src.is_empty() {
        return Err("trailing bytes");
    }
    Ok(())
}
#[cfg(test)]
#[path = "../../tests/controls/controls.rs"]
mod tests;

fn schedule(c: &Chunk, coins: &mut Coins, lin: &[F], scalars: &mut [sum::Scalar]) {
    for s in scalars.iter_mut() {
        s.beta = coins.field();
    }
    for i in 1..c.count {
        let r = coins.field();
        scalars[i - 1].link.w[1] = r;
        scalars[i].link.w[0] = r;
    }
    let iv = sum::bitsum(&hash::IV, lin);
    let mut next = c.count;
    for (side, root) in [c.left, c.right].into_iter().enumerate() {
        let i = if side == 0 { 0 } else { c.count - 1 };
        let r = coins.field();
        scalars[i].link.w[side] = r;
        if let Some(hash) = root {
            let a = coins.field();
            let b = coins.field();
            scalars[next].link = sum::Link {
                w: [a, b, r],
                c: (a * iv) ^ (b * sum::pin(hash, lin)),
            };
            next += 1;
        } else {
            scalars[i].link.c ^= r * if side == 0 {
                iv
            } else {
                sum::pin(c.digest, lin)
            };
        }
    }
}

fn project_columns(base: &[u16], w: &[F], p: &mut [F]) {
    use code::K;
    use field::tables;
    let t = tables();
    for (r, &weight) in base.as_chunks::<K>().0.iter().zip(w) {
        let c = weight.0.map(|v| t.log[v as usize]);
        for (x, &a) in p.iter_mut().zip(r) {
            let e = t.log[a as usize];
            for (y, k) in x.0.iter_mut().zip(c) {
                *y ^= t.exp[(e + k) as usize];
            }
        }
    }
}
