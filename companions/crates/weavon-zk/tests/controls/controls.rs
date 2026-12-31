use super::*;
use crate::control::code::{LAST, N, QUERIES, STEPS};

use alloc::format;
use std::eprintln;
struct TestEntropy(u64);
impl Entropy for TestEntropy {
    fn fill(&mut self, out: &mut [u8], _: &mut Fuel) -> weavon_disclose::Result<()> {
        for part in out.chunks_mut(8) {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            part.copy_from_slice(&self.0.to_le_bytes()[..part.len()]);
        }
        Ok(())
    }
}
fn fuel() -> Fuel {
    Fuel::new(usize::MAX, usize::MAX, 10)
}
fn fixture(n: usize) -> (Vec<u8>, Public) {
    let v: Vec<_> = (0..n)
        .map(|i| (197 * i + 37 * (i / 256) + 11) as u8)
        .collect();
    let mut mask = vec![0x77; n.div_ceil(8)];
    if !n.is_multiple_of(8) {
        mask[n / 8] &= (1 << (n % 8)) - 1;
    }
    let p = Public::new(&v, mask, &mut fuel()).unwrap();
    (v, p)
}
fn verify(p: &Public, buf: &[u8]) -> bool {
    verify_sha_chain(p, buf, &mut fuel()).is_ok()
}
fn proof(v: &[u8], p: &Public, mode: Mode) -> Vec<u8> {
    generate(p, v, mode, &mut TestEntropy(123), &mut fuel()).unwrap()
}
#[test]
fn smoke() {
    let (v, p) = fixture(4097);
    let buf = proof(&v, &p, Mode::Honest);
    drop(v);
    assert!(verify(&p, &buf));
    assert!(!verify(&p, &buf[..buf.len() - 1]));
}
#[test]
fn boundaries() {
    for n in [
        0,
        1,
        55,
        56,
        63,
        64,
        65,
        119,
        120,
        127,
        128,
        129,
        CAP * 64 - 2,
        CAP * 64,
        CAP * 64 + 1,
    ] {
        let (v, p) = fixture(n);
        let mut s = hash::IV;
        let stream = p.streams();
        for k in 0..p.blocks() {
            let block: [u8; 64] = core::array::from_fn(|j| {
                let i = 64 * k + j;
                if i < n { v[i] } else { stream.pad(i) }
            });
            s = circuit::trace(s, &block, false).1;
        }
        assert_eq!(hash::bytes(s), p.sha256_digest);
    }
}
#[test]
fn malformed() {
    let (v, mut p) = fixture(11);
    p.mask_bitmap[1] |= 128;
    assert!(p.check().is_err());
    assert!(prove_sha_chain(&p, &v, &mut TestEntropy(1), &mut fuel()).is_err());
    p.byte_len = usize::MAX;
    assert!(!verify(&p, HEADER));
    let (v, mut p) = fixture(543);
    p.revealed_bytes[0] ^= 1;
    assert!(prove_sha_chain(&p, &v, &mut TestEntropy(1), &mut fuel()).is_err());
    assert!(!verify(&p, b"bad"));
}
fn reject(name: &str, p: &Public, buf: &[u8], expected: Option<&str>) {
    let err = verify_reader(p, buf).expect_err(name);
    if let Some(want) = expected {
        assert_eq!(err, want, "{name}");
    }
    eprintln!("rejected {name} ({err})");
}
fn induced_digest(v: &[u8], p: &Public, mode: Mode) -> Hash {
    let mut s = hash::IV;
    for k in 0..p.blocks() {
        if mode == Mode::Restart && k == CAP {
            s = hash::IV;
        }
        let b: [u8; 64] = core::array::from_fn(|i| {
            let j = 64 * k + i;
            if j < v.len() {
                v[j]
            } else if let Mode::Padding(bit) = mode
                && j - p.byte_len == bit / 8
            {
                p.streams().pad(j) ^ (128 >> (bit % 8))
            } else {
                p.streams().pad(j)
            }
        });
        if mode == Mode::Flip && k == 8192 {
            s = circuit::trace(s, &b, true).1;
        } else {
            hash::compress(&mut s, &b);
        }
    }
    hash::bytes(s)
}
#[test]
#[ignore = "The full 1 MiB proof takes 16,385 blocks to generate and verify"]
fn full_size_controls() {
    let (v, p) = fixture(1 << 20);
    assert_eq!(p.blocks(), 16_385);
    let mut buf = proof(&v, &p, Mode::Honest);
    assert!(verify(&p, &buf));
    assert_eq!(
        hash::sha(&buf),
        weavon_base::hash::Digest32::from_hex(
            "f222152c1dde84b314c8075c1a58934d10220cd5bf367c27cb9c8619ea59a8c8"
        )
        .unwrap()
        .into_bytes()
    );
    eprintln!("valid original {} bytes", buf.len());
    let other = generate(&p, &v, Mode::Honest, &mut TestEntropy(432), &mut fuel()).unwrap();
    assert_ne!(other, buf);
    assert!(verify(&p, &other));
    drop(other);
    eprintln!("valid fresh proof, distinct transcript");
    let mut hidden = v.clone();
    let mut changes = 0;
    for (i, b) in hidden.iter_mut().enumerate() {
        if p.mask_bitmap[i / 8] >> (i % 8) & 1 == 0 {
            *b ^= 0xff;
            changes += 1;
        }
    }
    assert_eq!(changes, 262144);
    let alt = Public::new(&hidden, p.mask_bitmap.clone(), &mut fuel()).unwrap();
    assert_eq!(alt.revealed_bytes, p.revealed_bytes);
    assert_ne!(alt.sha256_digest, p.sha256_digest);
    let other = proof(&hidden, &alt, Mode::Honest);
    drop(hidden);
    assert!(verify(&alt, &other));
    drop(other);
    eprintln!("valid second witness with {changes} changed hidden bytes and a different digest");
    let mut q = p.clone();
    q.revealed_bytes[235] ^= 1;
    reject("reveal", &q, &buf, None);
    let mut q = p.clone();
    q.sha256_digest[6] ^= 8;
    reject("digest", &q, &buf, None);
    let mut q = p.clone();
    q.mask_bitmap[0] ^= 9;
    reject("mask", &q, &buf, None);
    let mut q = p.clone();
    q.revealed_bytes.pop();
    reject("missing reveal", &q, &buf, Some("short proof"));
    let h = (CAP + 2).next_power_of_two();
    let root = HEADER.len() + 32;
    let rounds = root + 32;
    let f = 2 * D;
    let m = rounds + f * (4 * h.ilog2() as usize + 2);
    let gates = m + f;
    let gate_terminal = gates + 4 * f * column::LOG;
    let wires = gate_terminal + 3 * f;
    let tensor = wires + (3 * column::LOG + 1) * f;
    let blind = tensor + ring::BYTES;
    let dots = blind + 2 * f;
    let eval = dots + pcs::LOG * 6 * f;
    let first = eval + 3 * f;
    let second = first + 32 + STEPS * 3 * f;
    let final_word = second + 32 + STEPS * 3 * f;
    let caps = final_word + LAST * f;
    let salt = caps + 3 * tree::CAP_BYTES;
    let data = salt + 32;
    let masks = data + 2 * ring::width(h);
    let path = data + 2 * pcs::lanes(h);
    let oracle0 = path + tree::depth(N) * 32;
    let oracle1 = oracle0 + tree::LEAF + tree::depth(fri::WIDTHS[0]) * 32;
    let frame = 32 + pcs::size(h) + sum::size(h);
    assert_eq!(tensor, rounds + sum::size(h));
    assert_eq!(first, blind + pcs::REDUCTION);
    assert_eq!(
        oracle1 + tree::LEAF + tree::depth(fri::WIDTHS[1]) * 32,
        salt + pcs::query_size(h)
    );
    assert_eq!(salt + QUERIES * pcs::query_size(h), HEADER.len() + frame);
    assert_eq!(buf.len(), 1_656_042);
    for (name, i) in [
        ("header", 0),
        ("join", 8),
        ("root", root),
        ("row mask evaluation", m),
        ("gate operands", gate_terminal),
        ("wire terminal", tensor - 1),
        ("tensor", tensor),
        ("wire mask projection", blind),
        ("round mask projection", blind + f),
        ("data evaluation", eval),
        ("mask evaluation", eval + f),
        ("test evaluation", eval + 2 * f),
        ("first FRI root", first),
        ("second FRI root", second),
        ("final codeword", final_word),
        ("source cap", caps),
        ("first FRI cap", caps + tree::CAP_BYTES),
        ("second FRI cap", caps + 2 * tree::CAP_BYTES),
        ("salt", salt),
        ("trace opening", data),
        ("round masks", masks),
        ("data blind", masks + f),
        ("mask blind", masks + 2 * f),
        ("test blind", masks + 3 * f),
        ("source path", path),
        ("first FRI oracle", oracle0),
        ("first FRI path", oracle0 + tree::LEAF),
        ("second FRI oracle", oracle1),
        ("second FRI path", oracle1 + tree::LEAF),
        ("next join", frame + 8),
        ("last path", buf.len() - 1),
    ] {
        buf[i] ^= 1;
        reject(name, &p, &buf, None);
        buf[i] ^= 1;
    }
    for (name, start, count, stride) in [
        ("row", rounds, h.ilog2() as usize, 4),
        ("column", gates, column::LOG, 4),
        ("wire", wires, column::LOG, 3),
        ("ring data", dots, pcs::LOG, 6),
        ("ring masks", dots + 3 * f, pcs::LOG, 6),
        ("FRI layer 0", first + 32, STEPS, 3),
        ("FRI layer 1", second + 32, STEPS, 3),
    ] {
        for j in 0..count {
            let i = start + (j * stride + 1) * f;
            buf[i] ^= 1;
            reject(&format!("{name} round {j}"), &p, &buf, None);
            buf[i] ^= 1;
        }
    }
    reject("truncated", &p, &buf[..buf.len() - 1], Some("short frame"));
    buf.push(0);
    reject("trailing", &p, &buf, Some("trailing bytes"));
    buf.pop();
    buf[8..8 + frame * 2].rotate_left(frame);
    reject("swapped chunks", &p, &buf, None);
    drop(buf);
    for (name, mode) in [
        ("block 8192 round 32", Mode::Flip),
        ("IV restart", Mode::Restart),
    ] {
        let mut q = p.clone();
        q.sha256_digest = induced_digest(&v, &p, mode);
        assert_ne!(q.sha256_digest, p.sha256_digest);
        let forged = proof(&v, &q, mode);
        reject(name, &q, &forged, Some("sumcheck"));
        let forged = proof(&v, &p, mode);
        reject(
            &format!("{name} original digest"),
            &p,
            &forged,
            Some("sumcheck"),
        );
    }
    for which in [0, 1] {
        let mut q = p.clone();
        if which == 0 {
            q.revealed_bytes[0] ^= 1;
        } else {
            q.sha256_digest[0] ^= 1;
        }
        reject(
            if which == 0 {
                "fresh false reveal"
            } else {
                "fresh false digest"
            },
            &q,
            &proof(&v, &q, Mode::Unchecked),
            Some("sumcheck"),
        );
    }
    for i in [0, 13, 63] {
        reject(
            &format!("fresh padding {i}"),
            &p,
            &proof(&v, &p, Mode::Padding(i)),
            Some("sumcheck"),
        );
        let mut q = p.clone();
        q.sha256_digest = induced_digest(&v, &p, Mode::Padding(i));
        assert_ne!(q.sha256_digest, p.sha256_digest);
        reject(
            &format!("fresh padding {i} recomputed digest"),
            &q,
            &proof(&v, &q, Mode::Padding(i)),
            Some("sumcheck"),
        );
    }
    for (mode, error) in [
        (Mode::BadFold, "fold consistency"),
        (Mode::BadDegree, "final degree"),
        (Mode::BadRing, "product sum"),
        (Mode::BadColumn, "column claim"),
    ] {
        reject(
            &format!("fresh {error}"),
            &p,
            &proof(&v, &p, mode),
            Some(error),
        );
    }
    for (n, mask) in [(0usize, 0), (55, 0), (56, 255), (120, 0), (127, 255)] {
        let (data, _) = fixture(n);
        let mut bitmap = vec![mask; n.div_ceil(8)];
        if !n.is_multiple_of(8) {
            bitmap[n / 8] &= (1 << (n % 8)) - 1;
        }
        let mut statement = Public::new(&data, bitmap, &mut fuel()).unwrap();
        let valid = proof(&data, &statement, Mode::Honest);
        assert!(verify(&statement, &valid));
        eprintln!("valid length {n}, mask {mask}");
        if !n.is_multiple_of(8) {
            statement.mask_bitmap[n / 8] |= 128;
            reject("unused bit", &statement, &valid, Some("bitmap"));
        }
    }
}

#[test]
fn independent_ring_and_blinding_identity() {
    use crate::control::field::{BITS, ONE, ZERO};
    use crate::control::ring::{Ring, offset, stripes, width};
    let mut coins = Coins::new([8; 32]);
    for h in [128, 512, 1024, 2048, 4096, 8192] {
        let mut w = vec![ZERO; h];
        w[h - 1] = coins.field();
        let point = sum::Point {
            weights: w,
            mask: vec![],
            xs: (0..column::LOG).map(|_| coins.field()).collect(),
            z: coins.field(),
        };
        let ring = Ring::new(&point);
        let mut wires = vec![ZERO; circuit::WIDTH];
        let mut pairs = Vec::new();
        for (j, chunk) in wires.as_chunks_mut::<16>().0.iter_mut().enumerate() {
            let bits = coins.word();
            let pads = coins.word();
            let k = (j * 7) % BITS;
            for (i, x) in chunk.iter_mut().enumerate() {
                if bits >> i & 1 != 0 {
                    *x ^= point.weights[h - 1];
                }
                if pads >> i & 1 != 0 {
                    *x ^= point.z * F::basis(k);
                }
            }
            pairs.push((bits, pads, k));
        }
        let t = ring.tensor(&wires);
        assert_eq!(
            ring.recover(&t),
            reduce::dot(&wires, &reduce::weights(&point.xs))
        );
        let pr = ring.project(&point, &t, [7; 32]);
        let mut target = ZERO;
        for (j, &(bits, pads, k)) in pairs.iter().enumerate() {
            let s = offset(h, j % stripes(h));
            target ^= pr.col[j / stripes(h)]
                * (pr.row[s + h - 1].scale(bits) ^ pr.row[s + h + k].scale(pads));
        }
        assert_eq!(pr.col.len(), width(h));
        assert_eq!(pr.target, target);
        assert_eq!(pr.row[..QUERIES], vec![ZERO; QUERIES]);
        let mut altered = t;
        altered[133] ^= ONE;
        assert_ne!(target, ring.project(&point, &altered, [7; 32]).target);
    }
}
