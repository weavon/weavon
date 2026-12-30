use alloc::{vec, vec::Vec};
mod digest;
mod field;
mod grid;
mod hash;
mod heap;
mod lanes;
mod linear;
mod links;
mod net;

mod container;
mod edwards;
mod form;
mod integer;
mod inventory;
pub mod multipage;
pub use inventory::FormCoins;

use crate::{Entropy, Error, Fuel};
use field::{D, F};
use hash::{Coins, Hash, tagged};
use net as circuit;
use net::{Row, WIDTH};
#[path = "../code.rs"]
mod code;
#[path = "../fri.rs"]
mod fri;
#[path = "../pcs.rs"]
mod pcs;
#[path = "../reduce.rs"]
mod reduce;
#[cfg(test)]
mod reference;
#[path = "../mask.rs"]
mod ring;
mod sum;
#[path = "../tree.rs"]
mod tree;
#[derive(Copy, Clone, PartialEq)]
enum Mode {
    Honest,
    #[cfg(test)]
    BadRing,
    #[cfg(test)]
    BadFold,
    #[cfg(test)]
    BadDegree,
}
type Base = u16;
const HEIGHT: usize = 4096;
const LIMB: usize = 2;
const PACK: usize = 16;
const Q: usize = 288;
const LENGTH: usize = 65536;
const DIMENSION: usize = 17920;
const FOLDS: usize = 2;
const STRIPES: usize = 4;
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

use crate::{BoundedBuf, Digest32, ReadAt, Statement, VerifiedPath, codec, relation, scoped};
use code::Code;
use weavon_base::hash::Sha256;
const MAGIC: &[u8; 8] = b"WZOR2208";
pub const RELATION_ID: &str = "zk.form_origin_v1";
pub const PROOF_BYTES: usize = 1_032_464;
pub fn parameters() -> Digest32 {
    Sha256::digest(b"weavon.zk.form.v2\0links=tensor256;p1;source=8192;fields=4;radix3=32768;sha256;sha512;Ed25519;RSA2048;h=4096;W=65536;K=17920;N=65536;Q=288;B=16;F=16x13;P=201b")
}
fn compile(s: &Statement<'_>, data: Option<&[u8]>, f: &mut Fuel) -> crate::Result<grid::Grid> {
    let mut g = grid::Grid::new(data.is_some(), grid::Wiring::of(s)?);
    let blank = [0; crate::WITNESS_BYTES];
    let form = g.form(s, data.unwrap_or(&blank))?;
    g.inventory(s, &form, f)?;
    Ok(g)
}

#[derive(Copy, Clone)]
struct Profile {
    magic: &'static [u8; 8],
    relation: codec::Relation,
    witness_bytes: usize,
    compile: fn(&Statement<'_>, Option<&[u8]>, &mut Fuel) -> crate::Result<grid::Grid>,
    domain: &'static [u8],
}
const FORM: Profile = Profile {
    magic: MAGIC,
    relation: codec::Relation {
        id: RELATION_ID,
        policy: codec::POLICY_ID,
        parameters,
        proof_bytes: PROOF_BYTES,
        pages: 1,
    },
    witness_bytes: crate::WITNESS_BYTES,
    compile,
    domain: hash::DOMAIN,
};
impl Profile {
    fn seed(self, context: &Hash, root: &Hash) -> Hash {
        hash::framed(self.domain, 11, &[self.magic, context, root])
    }
    fn prepare(self, s: &Statement<'_>, proving: bool, f: &mut Fuel) -> crate::Result<Hash> {
        let ctx = codec::context(s, &self.relation, f)?;
        if s.path.path().statement(f)? != s.path.statement() {
            return Err(Error::Statement);
        }
        f.reserve(heap::compile(grid::Wiring::of(s)?, proving))?;
        f.step(if proving { 3_200_000_000 } else { 900_000_000 })?;
        Ok(ctx.into_bytes())
    }
    fn generate(
        self,
        mut g: grid::Grid,
        context: Hash,
        rng: &mut dyn Entropy,
        f: &mut Fuel,
    ) -> crate::Result<BoundedBuf> {
        let rows = g.finish(HEIGHT)?;
        f.reserve(heap::prove(&g))?;
        let code = Code::new();
        let mut noise = Noise { rng, f };
        let commit = pcs::Commitment::build(&rows, &code, Mode::Honest, &mut noise)?;
        let mut bytes = Vec::with_capacity(PROOF_BYTES);
        bytes.extend(self.magic);
        bytes.extend(commit.root());
        let seed = self.seed(&context, &commit.root());
        let (hash, p, z) =
            sum::prove(seed, &mut bytes, &mut g, &rows, &commit).map_err(Error::Reduction)?;
        commit
            .open(&mut bytes, hash, &p, &z, &code)
            .map_err(Error::Reduction)?;
        if bytes.len() != PROOF_BYTES
            || bytes.len() != 8 + pcs::size(HEIGHT) + sum::ELEMENTS * D * LIMB
        {
            return Err(Error::Proof);
        }
        let mut buf = BoundedBuf::new();
        buf.extend_from_slice(&bytes, f)?;
        Ok(buf)
    }
    fn prove(
        self,
        s: &Statement<'_>,
        w: &mut dyn ReadAt,
        rng: &mut dyn Entropy,
        f: &mut Fuel,
    ) -> crate::Result<BoundedBuf> {
        scoped(f, |f| {
            let ctx = self.prepare(s, true, f)?;
            let tape = relation::read_size(w, self.witness_bytes, f)?;
            let g = (self.compile)(s, Some(&tape.0), f)?;
            if g.direct() != 0 {
                return Err(Error::Constraint);
            }
            self.generate(g, ctx, rng, f)
        })
    }
    fn verify(self, s: &Statement<'_>, proof: &[u8], f: &mut Fuel) -> crate::Result<()> {
        scoped(f, |f| {
            if proof.len() != PROOF_BYTES || !proof.starts_with(self.magic) {
                return Err(Error::Proof);
            }
            let context = self.prepare(s, false, f)?;
            let mut g = (self.compile)(s, None, f)?;
            g.finish(HEIGHT)?;
            f.reserve(heap::verify(&g))?;
            let root: Hash = proof[8..40].try_into().map_err(|_| Error::Proof)?;
            let mut rest = &proof[40..];
            let seed = self.seed(&context, &root);
            sum::verify(seed, &g, root, &mut rest, &Code::new()).map_err(Error::Reduction)?;
            if !rest.is_empty() {
                return Err(Error::Proof);
            }
            Ok(())
        })
    }

    fn release(
        self,
        path: &VerifiedPath,
        key_der: &[u8],
        policy: &[u8],
        proof: &[u8],
        f: &mut Fuel,
    ) -> weavon_disclose::Result<()> {
        self.verify(
            &Statement {
                path,
                public_projection: path.statement().as_bytes(),
                params: (self.relation.parameters)(),
                key_der,
                policy,
            },
            proof,
            f,
        )
        .map_err(|e| match e {
            Error::Budget(b) => weavon_disclose::Error::Budget(b),
            _ => weavon_disclose::Error::Witness,
        })
    }
}
pub fn prove_constrained(
    s: &Statement<'_>,
    w: &mut dyn ReadAt,
    rng: &mut dyn Entropy,
    f: &mut Fuel,
) -> crate::Result<BoundedBuf> {
    FORM.prove(s, w, rng, f)
}
pub fn verify_constrained(s: &Statement<'_>, proof: &[u8], f: &mut Fuel) -> crate::Result<()> {
    FORM.verify(s, proof, f)
}
pub struct ExperimentalVerifier<'a> {
    pub key_der: &'a [u8],
    pub policy: &'a [u8],
}
impl weavon_disclose::ZkProofVerifier for ExperimentalVerifier<'_> {
    fn verify(
        &mut self,
        path: &VerifiedPath,
        proof: &[u8],
        f: &mut Fuel,
    ) -> weavon_disclose::Result<()> {
        FORM.release(path, self.key_der, self.policy, proof, f)
    }
}
#[cfg(test)]
#[path = "../../tests/support/mod.rs"]
pub mod support;

#[cfg(test)]
mod tests {
    use super::*;
    use grid::{Grid, bytes};
    use net::{Kind, WIDTH, literal};
    use weavon_base::hash::{Sha256, Sha512};
    #[test]
    fn arithmetic() {
        for k in [
            Kind::Input,
            Kind::Distinct,
            Kind::Switch,
            Kind::Product,
            Kind::Field,
            Kind::Add,
            Kind::And,
            Kind::Sha256,
            Kind::Sha512,
        ] {
            let n = net::Net::new(k);
            std::eprintln!(
                "{k:?} wires={} ports={} gates={}",
                n.size(),
                n.external(),
                n.gates()
            );
            assert!(n.size() <= WIDTH);
        }
        let mut g = Grid::new(true, grid::Wiring::ED);
        for size in [0, 55, 56, 111, 112, 128, 1025] {
            let data: Vec<_> = (0..size).map(|i| (i * 41 + 3) as u8).collect();
            let input = g.input(&data);
            assert_eq!(
                bytes(&g.sha(&input, false)),
                Sha256::digest(&data).as_bytes()
            );
            assert_eq!(
                bytes(&g.sha(&input, true)),
                Sha512::digest(&data).as_bytes()
            );
        }
        let mut x = literal(&[255; 32]);
        x.pop();
        let p = g.apply(Kind::Field, &[&x[..], &x[..]].concat());
        assert_eq!(bytes(&p)[..2], 324u16.to_le_bytes());
        assert!(p[9..].iter().all(|b| b.value() == 0));
        assert_eq!(g.direct(), 0);
    }
}
#[cfg(test)]
#[path = "../../tests/constrained/checks.rs"]
mod checks;
