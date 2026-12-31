use weavon_base::Fuel;
use weavon_smt::{
    Error,
    proof_bridge::{BigRational as Q, Fraction},
};
#[test]
fn beyond_wire() -> Result<(), Error> {
    let f = &mut Fuel::new(1 << 23, 10_000_000, 64);
    let x = Q::integer(i128::MIN, f)?;
    let y = x.neg(f)?;
    let square = y.mul(&y, f)?;
    assert_eq!(square.to_wire(f), Err(Error::Range));
    assert_eq!(square.div(&x, f)?.to_wire(f)?.num, i128::MIN);
    let small = Q::integer(-1, f)?.div(&square, f)?;
    assert_eq!(small.floor(f)?.to_wire(f)?.num, -1);
    assert_eq!(small.mul(&square, f)?.to_wire(f)?.num, -1);
    let a = square.add(&x, f)?.sub(&square, f)?;
    assert_eq!(a.to_wire(f)?.num, i128::MIN);
    assert!(Q::from_wire(Fraction { num: 2, den: 4 }, f).is_err());
    Ok(())
}
use weavon_base::BoundedVec;
use weavon_smt::{
    Feasible, linear,
    proof_bridge::{Branch, Linear, Proof, Sort, Var},
};
fn row(a: &[i128], b: i128, strict: bool, f: &mut Fuel) -> Linear {
    let mut terms = BoundedVec::new();
    for (i, &v) in a.iter().enumerate() {
        if v != 0 {
            terms.push((Var(i as u32), v.into()), f).unwrap();
        }
    }
    Linear {
        terms,
        rhs: b.into(),
        strict,
    }
}
#[test]
fn escrow() {
    let f = &mut Fuel::new(1 << 24, 10_000_000, 64);
    let a = row(&[-1, 0], -60, false, f);
    let b = row(&[0, -1], -50, false, f);
    let c = row(&[1, 1], 100, false, f);
    let Feasible::Refuted(Proof::Farkas(d)) =
        linear(&[Sort::Real, Sort::Real], &[&a, &b, &c], f).unwrap()
    else {
        panic!()
    };
    assert_eq!(&*d.multipliers, &[1.into(); 3]);
    assert_eq!(d.rhs, (-10).into());
}
#[test]
fn integral_and_strict() {
    let f = &mut Fuel::new(1 << 24, 10_000_000, 64);
    let a = row(&[2], 1, false, f);
    let b = row(&[-2], -1, false, f);
    let Feasible::Refuted(Proof::Split { postorder }) = linear(&[Sort::Int], &[&a, &b], f).unwrap()
    else {
        panic!()
    };
    assert_eq!(postorder.len(), 3);
    for (node, expect) in postorder.iter().zip([[0, 1, 2], [1, 0, 2]]) {
        let Branch::Leaf(d) = node else { panic!() };
        assert_eq!(&*d.multipliers, &expect.map(Fraction::from));
    }
    let Feasible::Model(x) = linear(&[Sort::Real], &[&a, &b], f).unwrap() else {
        panic!()
    };
    assert_eq!(x[0], Fraction { num: 1, den: 2 });
    let s = row(&[-2], -1, true, f);
    let Feasible::Refuted(Proof::Farkas(d)) = linear(&[Sort::Real], &[&a, &s], f).unwrap() else {
        panic!()
    };
    assert!(d.strict);
    assert_eq!(d.rhs, 0.into());
}

#[test]
fn split_depth_and_sorts() {
    use weavon_smt::{Stop, proof_bridge::check_linear};
    for n in [16, 17] {
        let f = &mut Fuel::new(268435456, 200000000, 96);
        let vars: Vec<_> = (0..n).map(|i| Var(i as u32)).collect();
        let mut sorts: Vec<_> = (0..n).map(|_| Sort::Int).collect();
        let mut a = Vec::new();
        for i in 0..n {
            let mut c = vec![0; n];
            c[i] = -4;
            a.push(row(&c, -1, false, f));
        }
        a.push(row(&vec![2; n], 2 * n as i128 - 1, false, f));
        let rows: Vec<_> = a.iter().collect();
        let result = linear(&sorts, &rows, f);
        if n == 17 {
            assert_eq!(result.unwrap_err(), Stop::SplitDepth);
            continue;
        }
        let Feasible::Refuted(proof) = result.unwrap() else {
            panic!()
        };
        check_linear(&sorts, &rows, &vars, &proof, true, f).unwrap();
        for i in [0, 1, 15] {
            sorts[i] = Sort::Real;
            assert_eq!(
                check_linear(&sorts, &rows, &vars, &proof, true, f),
                Err(Error::Split)
            );
            sorts[i] = Sort::Int;
        }
        let Proof::Split { mut postorder } = proof else {
            panic!()
        };
        let Branch::Split { left, right, .. } = postorder.last_mut().unwrap() else {
            panic!()
        };
        *left = *right;
        assert_eq!(
            check_linear(&sorts, &rows, &vars, &Proof::Split { postorder }, true, f),
            Err(Error::Split)
        );
    }
}
#[test]
fn reject_scaled_and_unused() {
    use weavon_smt::proof_bridge::check_linear;
    let f = &mut Fuel::new(268435456, 200000000, 96);
    let a = row(&[2], 1, false, f);
    let b = row(&[-2], -1, false, f);
    for c in [row(&[4], 2, false, f), row(&[1], 4, false, f)] {
        let rows = [&a, &b, &c];
        let Feasible::Refuted(p) = linear(&[Sort::Int], &rows, f).unwrap() else {
            panic!()
        };
        assert_eq!(
            check_linear(&[Sort::Int], &rows, &[Var(0)], &p, true, f),
            Err(Error::Support)
        );
    }
}

#[test]
fn congruence_depth() {
    use weavon_smt::euf::{Application, Reason, close};
    use weavon_smt::proof_bridge::Symbol;
    let f = &mut Fuel::new(1 << 20, 10000, 32);
    let args = [[Var(2)], [Var(3)], [Var(0)], [Var(1)]];
    let apps = [0, 1, 2, 3].map(|i| Application {
        function: Symbol(0),
        args: &args[i],
        result: Var([4, 5, 2, 3][i]),
    });
    let result = close(
        6,
        &apps,
        &[(Var(0), Var(1), false), (Var(4), Var(5), true)],
        f,
    )
    .unwrap();
    assert_eq!(result.conflict, Some(1));
    assert_eq!(result.derivation.len(), 3);
    assert!(matches!(
        result.derivation[2].reason,
        Reason::Congruent(1, 0)
    ));
}

#[test]
fn preserve_wire_fractions_when_integer_normalization_overflows() {
    let f = &mut Fuel::new(1 << 24, 10_000_000, 64);
    let a = row(&[-1], -i128::MAX, false, f);
    let b = row(&[2], -1, false, f);
    let rows = [&a, &b];
    let Feasible::Refuted(p) = linear(&[Sort::Real], &rows, f).unwrap() else {
        panic!()
    };
    weavon_smt::proof_bridge::check_linear(&[Sort::Real], &rows, &[Var(0)], &p, true, f).unwrap();
}

#[test]
fn alternative_integer_splits() {
    use weavon_smt::proof_bridge::check_linear;
    let f = &mut Fuel::new(268435456, 200000000, 96);
    let sorts = [Sort::Int, Sort::Int, Sort::Int];
    let sat = [
        ([3, 1, -2], 0),
        ([1, 3, -3], -3),
        ([0, -1, 1], 2),
        ([-3, -3, 1], 0),
    ];
    let rows = sat.map(|(a, b)| row(&a, b, false, f));
    let Feasible::Model(x) = linear(&sorts, &rows.iter().collect::<Vec<_>>(), f).unwrap() else {
        panic!()
    };
    assert!(x.iter().all(|q| q.den == 1));
    for (a, b) in sat {
        assert!(a.iter().zip(x.iter()).map(|(c, q)| c * q.num).sum::<i128>() <= b);
    }
    let rows =
        [([-1, -1, -3], -2), ([-2, -2, 1], 4), ([3, 3, 2], -2)].map(|(a, b)| row(&a, b, false, f));
    let rows = rows.iter().collect::<Vec<_>>();
    let Feasible::Refuted(p) = linear(&sorts, &rows, f).unwrap() else {
        panic!()
    };
    check_linear(&sorts, &rows, &[Var(0), Var(1), Var(2)], &p, true, f).unwrap();
    let Proof::Split { postorder } = p else {
        panic!()
    };
    let mut depths: Vec<usize> = vec![];
    for node in postorder.iter() {
        depths.push(match node {
            Branch::Leaf(_) => 0,
            Branch::Split { left, right, .. } => {
                1 + depths[*left as usize].max(depths[*right as usize])
            }
        });
    }
    assert!(*depths.last().unwrap() <= 3);
}

#[test]
fn wide_coefficients() {
    let f = &mut Fuel::new(1 << 24, 20_000_000, 96);
    let n = (1_i128 << 125) + 17;
    let a = row(&[n, n - 1], -1, false, f);
    let b = row(&[1 - n, -n], -1, false, f);
    let c = row(&[-1, 1], 0, false, f);
    let sorts = [Sort::Real, Sort::Real];
    let rows = [&a, &b, &c];
    let Feasible::Refuted(p) = linear(&sorts, &rows, f).unwrap() else {
        panic!()
    };
    weavon_smt::proof_bridge::check_linear(&sorts, &rows, &[Var(0), Var(1)], &p, true, f).unwrap();
}

#[test]
fn unbounded_strip_keeps_the_split_depth_result() {
    use weavon_smt::Stop;
    let f = &mut Fuel::new(1 << 24, 10_000_000, 96);
    let a = row(&[-1, -1], -1, true, f);
    let b = row(&[2, 2], 3, true, f);
    let sorts = [Sort::Int, Sort::Int];
    assert_eq!(linear(&sorts, &[&a, &b], f), Err(Stop::SplitDepth));
    let c = row(&[2, 2], 5, true, f);
    let Feasible::Model(x) = linear(&sorts, &[&a, &c], f).unwrap() else {
        panic!()
    };
    assert_eq!(x[0].num + x[1].num, 2);
}
