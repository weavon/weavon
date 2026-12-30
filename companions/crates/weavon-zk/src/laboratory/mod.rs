use crate::{BoundedBuf, Digest32, Entropy, Error, Fuel, Statement, codec, relation, scoped};
use alloc::{vec, vec::Vec};
mod field;
#[path = "../transcript.rs"]
mod hash;
#[path = "../tiles.rs"]
mod tiles;
binary_protocol!();
use field::{D, F};
use hash::{Coins, Hash, tagged};

type Result<T> = core::result::Result<T, &'static str>;
type Base = u32;
const L: usize = 4;
const LIMB: usize = 4;
const PACK: usize = 32;
const Q: usize = 288;
const LENGTH: usize = 16384;
const DIMENSION: usize = 4096;
const FOLDS: usize = 1;
const STRIPES: usize = 4;
const HEIGHT: usize = 512;
const MAGIC: &[u8; 8] = b"WZLAB224";
const PREFIX: usize = MAGIC.len() + 32;
const SCHEDULE: usize = 2 * tiles::BLOCKS + 2;
const _: () =
    assert!(SCHEDULE <= HEIGHT && HEIGHT * STRIPES + Q + STRIPES * field::BITS <= DIMENSION);
fn query(c: &mut Coins) -> usize {
    c.word() as usize & (LENGTH - 1)
}
fn put(out: &mut Vec<u8>, slice: &[Base]) {
    for x in slice {
        out.extend_from_slice(&x.to_le_bytes());
    }
}
fn put_fields(out: &mut Vec<u8>, a: &[F]) {
    for x in a {
        put(out, &x.0)
    }
}
fn fields(input: &mut &[u8], n: usize) -> Result<Vec<F>> {
    Ok(take(input, n * 28)?
        .as_chunks::<28>()
        .0
        .iter()
        .map(|v| {
            F(core::array::from_fn(|i| {
                u32::from_le_bytes(v.as_chunks::<4>().0[i])
            }))
        })
        .collect())
}
fn project_columns(base: &[u32], w: &[F], p: &mut [F]) {
    for (r, &weight) in base.as_chunks::<DIMENSION>().0.iter().zip(w) {
        for (x, &a) in p.iter_mut().zip(r) {
            *x ^= weight.scale(a)
        }
    }
}
#[derive(Copy, Clone, PartialEq)]
enum Mode {
    Honest,
    #[cfg(test)]
    BadColumn,
    #[cfg(test)]
    BadRing,
    #[cfg(test)]
    BadFold,
    #[cfg(test)]
    BadDegree,
}
use circuit::Row;
use code::Code;
use tiles::schedule;
fn take<'a>(input: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (v, rest) = input.split_at_checked(n).ok_or("short proof")?;
    *input = rest;
    Ok(v)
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

fn bind(context: &Hash, seal: &Hash, root: &Hash) -> Hash {
    tagged(11, &[MAGIC, context, seal, root])
}
pub const PROOF_BYTES: usize = 40
    + 32
    + 28 * (4 * 9 + 3 + 109 + 224 * 32 + 77 + 9 + 2048)
    + 32
    + 2 * 256 * 32
    + 288 * (32 + 864 + 32 * (6 + 3) + 224);
pub const TILES: usize = HEIGHT / sum::TILE;
pub const RELATION_ID: &str = "laboratory.tape_copy_v1";
pub const POLICY_ID: &str = "laboratory.tape_policy_v1";
const TAPE: codec::Relation = codec::Relation {
    id: RELATION_ID,
    policy: POLICY_ID,
    parameters,
    proof_bytes: PROOF_BYTES,
    pages: 1,
};

/// Parameter digest of the `WZLAB224` control. Its equations omit the origin of the tape.
pub fn parameters() -> Digest32 {
    weavon_base::hash::Sha256::digest(b"weavon.zk.laboratory.v2\0relation=laboratory.tape_copy_v1;p1;profile=form1;source=8192;tree=32768;op=store,load,success,idle;sha256;h=512;K=4096;N=16384;Q=288;B=16x2;F=32x7")
}

pub fn prove_tape(
    s: &Statement<'_>,
    w: &mut dyn crate::ReadAt,
    nonce: &[u8; 32],
    rng: &mut dyn Entropy,
    f: &mut Fuel,
) -> crate::Result<BoundedBuf> {
    scoped(f, |f| {
        let ctx = codec::context(s, &TAPE, f)?.into_bytes();
        let tape = relation::read(w, f)?;
        relation::evaluate(s, &tape, true, f)?;
        f.reserve(320_000_000)?;
        f.step(1_200_000_000)?;
        let (rows, seal) = tiles::rows(ctx, *nonce, &tape.0);
        let c = tiles::instance(ctx, seal);
        let code = Code::new();
        let mut noise = Noise { rng, f };
        let commit = pcs::Commitment::build(&rows, &code, Mode::Honest, &mut noise)?;
        let mut frame = Vec::with_capacity(PROOF_BYTES);
        frame.extend_from_slice(MAGIC);
        frame.extend_from_slice(&seal);
        frame.extend_from_slice(&commit.root());
        let (seed, point, wires) = sum::prove(
            bind(&ctx, &seal, &commit.root()),
            &mut frame,
            &c,
            &rows,
            &commit,
        )
        .map_err(Error::Reduction)?;
        commit
            .open(&mut frame, seed, &point, &wires, &code)
            .map_err(Error::Reduction)?;
        if frame.len() != PROOF_BYTES
            || frame.len() != PREFIX + pcs::size(HEIGHT) + sum::size(HEIGHT)
        {
            return Err(Error::Proof);
        }
        let mut buf = BoundedBuf::new();
        buf.extend_from_slice(&frame, f)?;
        Ok(buf)
    })
}
pub fn verify_tape(s: &Statement<'_>, proof: &[u8], f: &mut Fuel) -> crate::Result<()> {
    scoped(f, |f| {
        let ctx = codec::context(s, &TAPE, f)?.into_bytes();
        if proof.len() != PROOF_BYTES || !proof.starts_with(MAGIC) {
            return Err(Error::Proof);
        }
        f.reserve(48_000_000)?;
        f.step(145_000_000)?;
        let mut seal = [0; 32];
        seal.copy_from_slice(&proof[8..PREFIX]);
        let mut root = [0; 32];
        root.copy_from_slice(&proof[PREFIX..PREFIX + 32]);
        let mut rest = &proof[PREFIX + 32..];
        let c = tiles::instance(ctx, seal);
        sum::verify(bind(&ctx, &seal, &root), &c, root, &mut rest, &Code::new())
            .map_err(Error::Reduction)?;
        if !rest.is_empty() {
            return Err(Error::Proof);
        }
        Ok(())
    })
}

pub fn verify_private(
    s: &Statement<'_>,
    w: &mut dyn crate::ReadAt,
    nonce: &[u8; 32],
    proof: &[u8],
    f: &mut Fuel,
) -> crate::Result<()> {
    scoped(f, |f| {
        let ctx = codec::context(s, &TAPE, f)?;
        if proof.len() != PROOF_BYTES || !proof.starts_with(MAGIC) {
            return Err(Error::Proof);
        }
        let tape = relation::read(w, f)?;
        relation::evaluate(s, &tape, false, f)?;
        f.step(2 * tiles::BLOCKS * 64 + 64)?;
        let mut h = weavon_base::hash::Sha256::new();
        h.update(ctx.as_bytes());
        h.update(nonce);
        for _ in 0..2 {
            h.update(&tape.0);
            h.update(&[0; tiles::BLOCKS * 64 - crate::WITNESS_BYTES]);
        }
        if h.finalize().as_bytes() != &proof[8..PREFIX] {
            return Err(Error::Proof);
        }
        verify_tape(s, proof, f)
    })
}

#[cfg(test)]
#[path = "../../tests/laboratory/forge.rs"]
mod forge;
#[cfg(test)]
#[path = "../../tests/laboratory/checks.rs"]
mod tests;
