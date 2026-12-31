use super::*;
use crate::{Fuel, TreeCoins, WITNESS_BYTES};
use weavon_base::hash::Sha256;

#[test]
fn inconsistent_copy_and_boundary() {
    let context = [0x33; 32];
    let nonce = [0x71; 32];
    let tape = [0x61; WITNESS_BYTES];
    let code = Code::new();
    let mut rng = TreeCoins::new([11; 32]);
    let mut f = Fuel::new(usize::MAX, usize::MAX, 4);
    for failure in 0..2 {
        let (mut rows, mut seal) = tiles::rows(context, nonce, &tape);
        if failure == 0 {
            let first = 1 + tiles::BLOCKS;
            let mut state = crate::sha::IV;
            for (i, row) in rows.iter_mut().enumerate().take(SCHEDULE) {
                let mut block = [0; 64];
                for (target, w) in block
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(&circuit::unpack(row)[8..24])
                {
                    target.copy_from_slice(&w.to_be_bytes());
                }
                if i == first {
                    block[0] ^= 1;
                }
                (*row, state) = circuit::trace(state, &block, false);
            }
            seal = crate::sha::bytes(state);
        } else {
            rows[sum::TILE] = circuit::trace(crate::sha::IV, &[0x61; 64], false).0;
        }
        let c = tiles::instance(context, seal);
        let mut noise = Noise {
            rng: &mut rng,
            f: &mut f,
        };
        let commit = pcs::Commitment::build(&rows, &code, Mode::Honest, &mut noise).unwrap();
        let seed = bind(&context, &seal, &commit.root());
        let mut bytes = Vec::new();
        let (next, point, wires) = sum::prove(seed, &mut bytes, &c, &rows, &commit).unwrap();
        commit
            .open(&mut bytes, next, &point, &wires, &code)
            .unwrap();
        assert_eq!(
            sum::verify(seed, &c, commit.root(), &mut bytes.as_slice(), &code),
            Err("sumcheck")
        );
    }
}

#[test]
fn transcript_and_distinct_starts() {
    let context = core::array::from_fn(|i| i as u8);
    let seed = bind(&context, &[11; 32], &[9; 32]);
    assert_eq!(
        seed,
        [
            179, 209, 239, 146, 86, 56, 230, 23, 23, 121, 23, 111, 60, 229, 233, 149, 221, 255, 1,
            9, 244, 130, 217, 60, 235, 214, 136, 199, 58, 86, 95, 189
        ]
    );
    assert_ne!(tagged(12, &[b"abc", b"d"]), tagged(12, &[b"ab", b"cd"]));
    let q = tree::queries(seed).unwrap();
    assert_eq!(q.len(), 288);
    let mut h = Sha256::new();
    for (i, &x) in q.iter().enumerate() {
        assert!(x < LENGTH && !q[..i].contains(&x));
        h.update(&(x as u16).to_le_bytes());
    }
    assert_eq!(
        h.finalize().into_bytes(),
        [
            74, 234, 180, 123, 237, 6, 182, 21, 84, 184, 15, 114, 131, 131, 240, 250, 125, 144,
            221, 135, 148, 168, 63, 229, 230, 122, 231, 2, 180, 1, 182, 130
        ]
    );
}
