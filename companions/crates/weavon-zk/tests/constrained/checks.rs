use super::{FORM, PROOF_BYTES, compile, support::*, verify_constrained};
use crate::Error;
use alloc::vec;
use core::str;

#[test]
fn dishonest_proofs() {
    for (i, table) in [(0, 1), (0, 2), (0, 3), (2, 3), (3, 3), (0, 4), (0, 5)] {
        let case = CASES[i];
        let p = case.origin_path();
        let projection = p.statement();
        let statement = case.origin_statement(&p, &projection);
        let mut f = fuel();
        let ctx = FORM.prepare(&statement, true, &mut f).unwrap();
        let mut t = case.tape();
        let text = str::from_utf8(case.pdf).unwrap();
        let base = text.find("/Contents <").unwrap() + "/Contents <".len();
        let hex = &text[base..base + 4096];
        let end = (usize::from_str_radix(&hex[4..8], 16).unwrap() + 4) * 2;
        let slot = match table {
            1 => Some(text.find("/ByteRange [0 ").unwrap() + 15),
            2 => Some(base + hex.find("06092a864886f70d010904").unwrap() + 30),
            3 => Some(base + end - 1),
            4 => Some(text.find("(Record)").unwrap() + 1),
            _ => None,
        };
        if let Some(j) = slot {
            let b = &mut t.0[4 + j];
            *b = match *b {
                b'a' => b'c',
                b'f' => b'd',
                _ => *b ^ 1,
            };
        }
        let mut grid = compile(&statement, Some(&t.0), &mut f).unwrap();
        if table == 5 {
            assert_eq!(grid.direct(), 0);
            grid.change_root().unwrap();
        } else {
            assert_ne!(grid.direct(), 0)
        }
        let mut coins = TestCoins(712 + table as u64);
        let proof = FORM.generate(grid, ctx, &mut coins, &mut f).unwrap();
        assert_eq!(proof.len(), PROOF_BYTES);
        assert_eq!(
            verify_constrained(&statement, &proof, &mut f),
            Err(Error::Reduction("sumcheck")),
            "fixture {i} table {table}"
        );
        std::eprintln!("table={table} fixture={i} sumcheck rejected");
    }
}
#[test]
fn wrong_projection_and_budget() {
    let case = CASES[0];
    let p = case.origin_path();
    let mut invalid = vec![0; PROOF_BYTES];
    invalid[..8].copy_from_slice(super::MAGIC);
    let wrong = crate::Digest32::from_bytes([0; 32]);
    let mut s = case.origin_statement(&p, &wrong);
    assert_eq!(
        verify_constrained(&s, &invalid, &mut fuel()),
        Err(Error::Statement)
    );
    let projection = p.statement();
    s.public_projection = projection.as_bytes();
    invalid[..8].copy_from_slice(b"WZORG208");
    assert_eq!(
        verify_constrained(&s, &invalid, &mut fuel()),
        Err(Error::Proof)
    );
    invalid[..8].copy_from_slice(super::MAGIC);
    let mut budget = crate::Fuel::new(1000, 1000, 16);
    assert!(matches!(
        verify_constrained(&s, &invalid, &mut budget),
        Err(Error::Budget(_))
    ));
    assert_eq!(budget.depth(), 0);
    s.key_der = CASES[2].key;
    assert_eq!(
        verify_constrained(&s, &invalid, &mut fuel()),
        Err(Error::Statement)
    );
}
