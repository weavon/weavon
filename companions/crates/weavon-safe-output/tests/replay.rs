use weavon_base::{BudgetError, Fuel, hash::Sha256};
use weavon_safe_output::{ActiveActionCode::*, PreservationVerdict::*, TileKind::*, *};

type Atom<'a> = CanonicalAtomRef<'a>;

fn atom(id: &str) -> Atom<'_> {
    Atom {
        page: 1,
        atom_id: id,
        kind_code: 1,
        owner_id: "sentence",
        role_code: 2,
        paint_sha256: Sha256::digest(b"paint"),
        semantics_sha256: Sha256::digest(id.as_bytes()),
    }
}

fn sentence() -> [Atom<'static>; 3] {
    [atom("Do"), atom("not"), atom("pay.")]
}

fn replay<'a>(
    a: &'a [Atom<'a>],
    b: &'a [Atom<'a>],
    original: &[u64],
    input: &[u64],
    cover: &[ActiveCoverRef<'a>],
) -> PreservationVerdict<'a> {
    verify_preservation(
        a,
        b,
        original,
        input,
        cover,
        &mut Fuel::new(100_000, 100_000, 4),
    )
    .unwrap()
}

#[test]
fn do_not_pay() {
    let words = sentence();
    assert!(
        matches!(replay(&words,&words,&[3],&[3],&[]),Preserved{covered:3,total:3,tiles} if tiles.iter().all(|t|t.kind==Same))
    );
    let shortened = [atom("Do"), atom("pay.")];
    assert!(
        matches!(replay(&words,&shortened,&[3],&[2],&[]),ContentChanged{tiles,covered:2,total:3} if tiles[1].atom_id=="not" && tiles[1].kind==ReferenceOnly)
    );
    assert!(
        matches!(replay(&shortened,&words,&[2],&[3],&[]),ContentChanged{tiles,covered:2,total:2} if tiles[1].kind==InputOnly)
    );
    let mut swapped = words.clone();
    swapped.swap(0, 1);
    assert!(
        matches!(replay(&words,&swapped,&[3],&[3],&[]),ContentChanged{tiles,covered:3,total:3} if tiles.iter().all(|t|t.kind==Same))
    );
}

#[test]
fn every_payload_field_counts() {
    let a = sentence();
    for i in 0..5 {
        let mut b = a.clone();
        match i {
            0 => b[1].kind_code = 2,
            1 => b[1].owner_id = "else",
            2 => b[1].role_code = 3,
            3 => b[1].paint_sha256 = Sha256::digest(b"color"),
            _ => b[1].semantics_sha256 = Sha256::digest(b"now"),
        }
        assert!(
            matches!(replay(&a,&b,&[3],&[3],&[]),ContentChanged{tiles,covered:2,total:3} if tiles[1].kind==Changed)
        );
    }
}

#[test]
fn page_counts_include_every_blank() {
    let mut a = sentence();
    a[2].page = 3;
    assert!(matches!(
        replay(&a, &a, &[2, 0, 1], &[2, 0, 1], &[]),
        Preserved { .. }
    ));
    assert!(matches!(
        replay(&a, &a, &[2, 0, 1], &[2, 0, 1, 0], &[]),
        ContentChanged { .. }
    ));
    for bad in [&[2, 1][..], &[1, 1, 1], &[2, 0, 2], &[u64::MAX, 0, 1], &[]] {
        assert!(matches!(
            replay(&a, &a, bad, &[2, 0, 1], &[]),
            InvalidCoverInvariant(_)
        ));
        assert!(matches!(
            replay(&a, &a, &[2, 0, 1], bad, &[]),
            InvalidCoverInvariant(_)
        ));
    }
    a[0].page = 0;
    assert!(matches!(
        replay(&a, &a, &[2, 0, 1], &[2, 0, 1], &[]),
        InvalidCoverInvariant(_)
    ));
}

#[test]
fn zero_population_never_preserves() {
    for pages in [&[0][..], &[0, 0]] {
        assert_eq!(replay(&[], &[], pages, pages, &[]), EmptyPopulation);
    }
    assert!(matches!(
        replay(&[], &[], &[], &[], &[]),
        InvalidCoverInvariant(_)
    ));
    assert!(matches!(
        replay(&[], &[], &[0], &[0, 0], &[]),
        ContentChanged {
            total: 0,
            covered: 0,
            ..
        }
    ));
    assert!(
        matches!(replay(&[],&sentence(),&[0],&[3],&[]),ContentChanged{total:0,covered:0,tiles} if tiles.len()==3)
    );
}

#[test]
fn active_cover_keys_and_removal() {
    let a = sentence();
    let verdict = |action, covered_keys| {
        replay(
            &a,
            &a,
            &[3],
            &[3],
            &[ActiveCoverRef {
                action,
                covered_keys,
            }],
        )
    };
    assert!(matches!(verdict(Removed, &[]), Preserved { .. }));
    assert!(matches!(
        verdict(Removed, &[(1, "not")]),
        InvalidCoverInvariant(_)
    ));
    assert!(matches!(
        verdict(Rewritten, &[(1, "Do"), (1, "not")]),
        Preserved { .. }
    ));
    for action in [Rewritten, Refused] {
        for keys in [
            &[(1, "Do"), (1, "Do")][..],
            &[(1, "not"), (1, "Do")],
            &[(2, "Do")],
            &[(1, "absent")],
        ] {
            assert!(matches!(verdict(action, keys), InvalidCoverInvariant(_)));
        }
    }
}

#[test]
fn duplicates_on_either_side_fail() {
    let a = sentence();
    let mut b = a.clone();
    b[2].atom_id = "Do";
    assert!(matches!(
        replay(&a, &b, &[3], &[3], &[]),
        InvalidCoverInvariant(_)
    ));
    assert!(matches!(
        replay(&b, &a, &[3], &[3], &[]),
        InvalidCoverInvariant(_)
    ));
    b[2].page = 2;
    assert!(matches!(
        replay(&b, &b, &[2, 1], &[2, 1], &[]),
        Preserved { .. }
    ));
}

#[test]
fn all_subset_pairs_tile_the_union_once() {
    let subset = |mask: u8| {
        ["z", "b", "a", "p"]
            .iter()
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .map(|(_, id)| atom(id))
            .collect::<Vec<_>>()
    };
    for a in 0u8..16 {
        for b in 0u8..16 {
            let (aa, bb) = (subset(a), subset(b));
            let v = replay(&aa, &bb, &[aa.len() as u64], &[bb.len() as u64], &[]);
            assert_eq!(matches!(v, Preserved { .. }), a == b && a != 0);
            match v {
                Preserved {
                    tiles,
                    covered,
                    total,
                }
                | ContentChanged {
                    tiles,
                    covered,
                    total,
                } => {
                    assert_eq!(total, a.count_ones() as u64);
                    assert_eq!(covered, (a & b).count_ones() as u64);
                    assert_eq!(tiles.len(), (a | b).count_ones() as usize);
                    assert!(tiles.windows(2).all(|w| w[0].atom_id < w[1].atom_id));
                    for t in tiles.iter() {
                        let find = |rows: &[Atom]| {
                            rows.iter()
                                .any(|r| r.atom_id == t.atom_id && r.page == t.page)
                        };
                        assert_eq!(
                            t.kind,
                            match (find(&aa), find(&bb)) {
                                (true, true) => Same,
                                (true, false) => ReferenceOnly,
                                (false, true) => InputOnly,
                                _ => unreachable!(),
                            }
                        );
                    }
                }
                EmptyPopulation => assert_eq!(a | b, 0),
                _ => panic!("valid cover refused"),
            }
        }
    }
}

#[test]
fn exact_replay_budget() {
    let a = sentence();
    let check = |fuel: &mut Fuel| verify_preservation(&a, &a, &[3], &[3], &[], fuel);
    let mut f = Fuel::new(10000, 10000, 1);
    let expected = check(&mut f).unwrap();
    let (bytes, steps) = (10000 - f.bytes_left(), 10000 - f.steps_left());
    assert_eq!(check(&mut Fuel::new(bytes, steps, 1)), Ok(expected));
    assert_eq!(
        check(&mut Fuel::new(bytes - 1, steps, 1)),
        Err(BudgetError::BytesExhausted)
    );
    assert_eq!(
        check(&mut Fuel::new(bytes, steps - 1, 1)),
        Err(BudgetError::StepsExhausted)
    );
}
