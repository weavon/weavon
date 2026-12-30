pub mod support;
use std::cell::RefCell;
use support::{CASES, Tape, TestCoins, multi::DOCS};
use weavon_zk::{
    BoundedBuf, BudgetError, Entropy, Error, Fuel, ReadAt, Result, Statement,
    origin::{self, multipage},
};

#[path = "../../../tests/heap.rs"]
mod heap;
const MIB: usize = 1 << 20;
type Prove = fn(&Statement<'_>, &mut dyn ReadAt, &mut dyn Entropy, &mut Fuel) -> Result<BoundedBuf>;
type Verify = fn(&Statement<'_>, &[u8], &mut Fuel) -> Result<()>;

fn measured<T>(bytes: usize, run: impl FnOnce(&mut Fuel) -> T) -> (T, usize, usize) {
    let mut f = Fuel::new(bytes, usize::MAX, 16);
    let (value, peak) = heap::measure(|| run(&mut f));
    assert_eq!(f.depth(), 0);
    (value, peak, bytes - f.bytes_left())
}

fn audit<T>(name: &str, limit: usize, run: impl Fn(&mut Fuel) -> Result<T>) -> T {
    let (result, peak, charged) = measured(512 * MIB, &run);
    eprintln!("{name} charged={charged} peak={peak}");
    assert!(peak < charged && charged <= limit * MIB, "{name}");
    for bytes in [0, MIB, peak / 2, peak] {
        let (refused, live, _) = measured(bytes, &run);
        assert!(
            matches!(refused, Err(Error::Budget(BudgetError::BytesExhausted))),
            "{name} {bytes}"
        );
        assert!(live <= bytes, "{name} {bytes} {live}");
    }
    result.unwrap()
}

fn check(name: &str, s: &Statement<'_>, tape: Tape, (prove, verify): (Prove, Verify)) {
    let tape = RefCell::new(tape);
    let proof = audit(&format!("{name} prove"), 600, |f| {
        prove(s, &mut *tape.borrow_mut(), &mut TestCoins(3), f)
    });
    audit(&format!("{name} verify"), 450, |f| verify(s, &proof, f));
}

#[test]
fn charges_cover_peak_heap() {
    let entry: (Prove, Verify) = (origin::prove_constrained, origin::verify_constrained);
    for (name, case) in [("Ed25519", CASES[0]), ("RSA", CASES[2]), ("PSS", CASES[3])] {
        let path = case.origin_path();
        let projection = path.statement();
        let s = case.origin_statement(&path, &projection);
        check(name, &s, case.tape(), entry);
    }
    let entry: (Prove, Verify) = (multipage::prove_constrained, multipage::verify_constrained);
    for (name, doc) in [("Ed25519", DOCS[1]), ("RSA", DOCS[3]), ("PSS", DOCS[5])] {
        let path = doc.path();
        let projection = path.statement();
        let s = doc.statement(&path, &projection);
        check(&format!("{name} 8 pages"), &s, doc.tape(), entry);
    }
}
