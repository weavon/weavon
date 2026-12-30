#[path = "../examples/support/mod.rs"]
mod support;
use std::ops::Range;
use support::*;
use weavon_base::{
    hash::Sha256,
    json::{JsonKind, JsonValue},
};
use weavon_disclose::*;
use weavon_proof_check::wire;

const M: MaskId<'static> = MaskId("m_1");
const N: MaskId<'static> = MaskId("m_2");
const PROOF: &[u8] = b"detached witness";
const ONE: &str = include_str!("fixtures/rfc8-1.json");
const TWO: &str = include_str!("fixtures/rfc8-2.json");
const THREE: &str = include_str!("fixtures/rfc8-3.json");
const FORBIDDEN: &[&str] = &[
    "original_digest",
    "original_digest_sha256",
    "original_pdf_digest",
    "original_signature",
    "pades_signature",
    "pades_signature_digest",
    "source_digest",
    "source_pdf_digest",
    "input_digest",
    "input_digest_sha256",
    "removed_count",
    "hidden_count",
    "redacted_count",
    "redacted_word_count",
    "removed_unit_count",
    "removed_text",
    "paragraph_count",
    "paragraph_index",
    "total_leaves",
    "unit_index",
    "source_position",
    "verdict",
    "passed",
    "valid",
    "status",
    "is_valid",
    "checked",
    "accepted",
    "verified",
    "checker_verdict",
];

fn signed() -> DocumentHandle {
    DocumentHandle::SignedBy {
        signer_key: Sha256::digest(b"signer"),
        signer_subject: "CN=Fixture".into(),
        policy: policy(),
        relation_id: "zk.signed_pdf_radix3_v1".into(),
        proof_system: ProofSystem::HashMaskedZkV1,
        witness: WitnessProofHandle {
            proof_id: "zkp_1234567890abcdef".into(),
            proof_digest: Sha256::digest(PROOF),
            proof_bytes: PROOF.len() as u64,
        },
    }
}

fn build<'a>(units: &'a [Unit<'a>], p: u32, seed: u64) -> PrivateTree<'a> {
    let f = &mut budget();
    commit(
        units,
        Capacity::new(p, f).unwrap(),
        &mut FixtureEntropy(seed),
        f,
    )
    .unwrap()
}

fn project(
    tree: &PrivateTree<'_>,
    visible: &[Range<usize>],
    masks: &[MaskId<'_>],
    handle: &DocumentHandle,
) -> Result<PublicPath> {
    open(
        tree,
        &ApprovedPlan {
            visible,
            masks,
            handle,
            output: pin(tree.commitment().capacity.pages()),
        },
        &mut budget(),
    )
}

fn refuse(json: &str) -> Error {
    let f = &mut budget();
    let result = verify_logical_json(
        json.as_bytes(),
        &ObservedRelease {
            output: pin(1),
            steps: &[],
        },
        f,
    );
    assert_eq!(f.depth(), 0);
    let e = result.err().expect("expected rejection");
    assert_ne!(e, Error::Observation, "reached the file check");
    e
}

fn replace(s: &str, from: &str, to: &str) -> String {
    assert!(s.contains(from), "{from}");
    s.replacen(from, to, 1)
}

#[test]
fn public_dimensions_and_typed_failures() {
    let f = &mut budget();
    for (p, l, h) in [(1, 7, 15), (10, 9, 19), (20, 10, 20), (100, 11, 23)] {
        let c = Capacity::new(p, f).unwrap();
        assert_eq!(
            (c.units(), c.layers(), c.height(), c.leaves()),
            (1280 * u64::from(p), l, h, 1 << h)
        );
    }
    for p in [0, 65536, u32::MAX] {
        assert_eq!(Capacity::new(p, f), Err(Error::Capacity));
    }
    let class = Capacity::new(1, f).unwrap();
    for units in [&[][..], &[Unit::ParaBreak; 1281][..]] {
        assert!(matches!(
            commit(units, class, &mut FixtureEntropy(5), f),
            Err(Error::Capacity)
        ));
    }
    for (value, width) in [("", 0), ("é", 1), ("éé", 3)] {
        let unit = Unit::Fixed {
            template: "a.b",
            slot: "x",
            width,
            value,
            outline: pin(1).digest,
        };
        assert!(matches!(
            commit(&[unit], class, &mut FixtureEntropy(1), f),
            Err(Error::Schema)
        ));
    }
}

#[test]
fn every_gap_size_through_the_real_one_page_frame() {
    let units = [word("visible"); 1280];
    let tree = build(&units, 1, 688);
    let handle = registered();
    for g in 1..=1280 {
        let f = &mut budget();
        let visible = std::iter::once(g..g + 1)
            .take(usize::from(g < 1280))
            .collect::<Vec<_>>();
        let mut observed = vec![ObservedStep::Mask(M)];
        if g < 1280 {
            observed.push(ObservedStep::Visible(word("visible")));
        }
        if g < 1279 {
            observed.push(ObservedStep::Mask(N));
        }
        let masks = if g < 1279 { &[M, N][..] } else { &[M][..] };
        let public = project(&tree, &visible, masks, &handle).unwrap();
        let frame = encode_frame(&public, f).unwrap();
        let checked = check_path(
            &frame,
            &ObservedRelease {
                output: pin(1),
                steps: &observed,
            },
            f,
        )
        .unwrap();
        assert_eq!(checked.commitment(), tree.commitment());
        assert_eq!(checked.public_words(), u64::from(g < 1280));
        assert!(checked.mask_ids().eq(masks.iter().map(|id| id.0)));
        if g == 1280 {
            let file = ObservedRelease {
                output: pin(1),
                steps: &observed,
            };
            let accepted = release(&frame, &file, checked.statement(), None, f).unwrap();
            let cert = emit_certificate(&accepted, info(), f).unwrap();
            assert_eq!(
                replay_certificate(&cert, &accepted, info(), f),
                Ok(CheckerResult::Inapplicable)
            );
            assert_eq!(checked.word_inventory(), b"[]");
        }
    }
}

#[test]
fn fitting_and_oversized_classes() {
    for p in [1, 10] {
        let n = p as usize * 1280;
        let words = p as usize * 40;
        let units = vec![word("Approved"); n];
        let tree = build(&units, p, 421);
        let handle = registered();
        let all = project(&tree, &[0..n / 2, n / 2..n], &[], &handle).unwrap();
        for _ in 0..2 {
            assert_eq!(
                encode_frame(&all, &mut budget()),
                Err(Error::EnvelopeOverflow)
            );
        }
        let path = project(&tree, &[0..words / 2, n - words / 2..n], &[M], &handle).unwrap();
        let frame = encode_frame(&path, &mut budget()).unwrap();
        let mut steps = vec![ObservedStep::Visible(word("Approved")); words];
        steps.insert(words / 2, ObservedStep::Mask(M));
        let checked = check_path(
            &frame,
            &ObservedRelease {
                output: pin(p),
                steps: &steps,
            },
            &mut budget(),
        )
        .unwrap();
        assert_eq!(checked.public_words(), words as u64);
        assert_eq!(frame.len(), p as usize * 65536);
        println!(
            "pages={} p={p} words={words} frame={} rejected={n}",
            checked.output_pin().page_count,
            frame.len()
        );
    }
}

#[test]
fn approved_ranges_fixed_slots_and_masks() {
    let fixed = Unit::Fixed {
        template: "test.v1",
        slot: "client",
        width: u32::MAX,
        value: "Ω",
        outline: pin(1).digest,
    };
    let units = [fixed, word("secret"), fixed, Unit::ParaBreak];
    let tree = build(&units, 1, 921);
    let h = registered();
    for (ranges, masks) in [
        (&[0..2, 1..3][..], &[M][..]),
        (&[2..3, 0..1], &[M]),
        (std::slice::from_ref(&(0..5)), &[]),
        (std::slice::from_ref(&(1..1)), &[M]),
        (std::slice::from_ref(&(1..2)), &[M]),
        (&[], &[M, N]),
    ] {
        assert_eq!(project(&tree, ranges, masks, &h), Err(Error::Plan));
    }
    assert_eq!(
        project(&tree, &[0..1, 2..3], &[M, N], &h),
        Err(Error::Duplicate)
    );
    assert_eq!(
        project(&tree, std::slice::from_ref(&(1..2)), &[M, M], &h),
        Err(Error::Duplicate)
    );
    let path = project(&tree, std::slice::from_ref(&(2..3)), &[M, N], &h).unwrap();
    let file = ObservedRelease {
        output: pin(1),
        steps: &[
            ObservedStep::Mask(M),
            ObservedStep::Visible(fixed),
            ObservedStep::Mask(N),
        ],
    };
    let frame = encode_frame(&path, &mut budget()).unwrap();
    let result = check_path(&frame, &file, &mut budget()).unwrap();
    assert_eq!(result.visible_units().next().unwrap().borrowed(), fixed);
    assert_eq!(result.public_words(), 0);
    let text = String::from_utf8(
        encode_logical_json(&path, &mut budget())
            .unwrap()
            .into_vec(),
    )
    .unwrap();
    assert_eq!(refuse(&replace(&text, "m_2", "m_1")), Error::Duplicate);
}

#[test]
fn hiding_with_different_private_populations() {
    let mut lengths = Vec::new();
    let mut roots = Vec::new();
    let clear = word("public");
    for (hidden, seed) in [
        (vec![word("Seraphina")], 135),
        (
            vec![
                word("Orion"),
                word("Davenport"),
                Unit::ParaBreak,
                word("Cassiopeia"),
                Unit::ParaBreak,
            ],
            874,
        ),
    ] {
        let units = [&[clear][..], &hidden, &[clear][..]].concat();
        let tree = build(&units, 1, seed);
        let path = project(
            &tree,
            &[0..1, units.len() - 1..units.len()],
            &[M],
            &registered(),
        )
        .unwrap();
        let f = &mut budget();
        let frame = encode_frame(&path, f).unwrap();
        let json = encode_logical_json(&path, f).unwrap();
        let steps = [
            ObservedStep::Visible(clear),
            ObservedStep::Mask(M),
            ObservedStep::Visible(clear),
        ];
        let file = ObservedRelease {
            output: pin(1),
            steps: &steps,
        };
        let ok = release(&frame, &file, path.statement(f).unwrap(), None, f).unwrap();
        let bad = check_path(
            &frame,
            &ObservedRelease {
                output: pin(2),
                steps: &steps,
            },
            f,
        )
        .err()
        .unwrap();
        let cert = emit_certificate(&ok, info(), f).unwrap();
        let doc = JsonValue::parse_bytes(&json, f).unwrap();
        let edges = doc
            .root()
            .get("steps")
            .unwrap()
            .element(1)
            .unwrap()
            .get("edges")
            .unwrap();
        assert_eq!(edges.kind(), JsonKind::Array(7));
        lengths.push(frame.len());
        roots.push(ok.path().root());
        let error = format!("{bad:?}");
        for bytes in [&json[..], &frame[..], &cert[..], error.as_bytes()] {
            let contains = |s: &str| bytes.windows(s.len()).any(|part| part == s.as_bytes());
            for key in FORBIDDEN {
                assert!(!contains(&format!("\"{key}\"")));
            }
            for name in ["Seraphina", "Orion", "Davenport", "Cassiopeia"] {
                assert!(!contains(name));
            }
        }
    }
    assert_eq!(lengths, [65536, 65536]);
    assert_ne!(roots[0], roots[1]);
}

#[test]
fn entropy_failure_collisions_and_rejection_sampling() {
    struct Failing;
    impl Entropy for Failing {
        fn fill(&mut self, _: &mut [u8], _: &mut Fuel) -> Result<()> {
            Err(Error::Entropy)
        }
    }
    let class = Capacity::new(1, &mut budget()).unwrap();
    let units = [word("ok")];
    assert!(matches!(
        commit(&units, class, &mut Failing, &mut budget()),
        Err(Error::Entropy)
    ));
    assert!(matches!(
        commit(
            &units,
            class,
            &mut FixtureEntropy(0),
            &mut Fuel::new(8 << 20, 100_000, 8)
        ),
        Err(Error::Budget(BudgetError::StepsExhausted))
    ));
    struct Repeat {
        source: FixtureEntropy,
        draws: usize,
        names: usize,
    }
    impl Entropy for Repeat {
        fn fill(&mut self, out: &mut [u8], f: &mut Fuel) -> Result<()> {
            self.draws += 1;
            if out.len() == 16 {
                self.names += 1;
            }
            if self.draws == 2 || out.len() == 16 && matches!(self.names, 1 | 2 | 16 | 17) {
                out.fill(0);
                Ok(())
            } else {
                self.source.fill(out, f)
            }
        }
    }
    let mut rng = Repeat {
        source: FixtureEntropy(9),
        draws: 0,
        names: 0,
    };
    let tree = commit(&units, class, &mut rng, &mut budget()).unwrap();
    assert_eq!(rng.names, 32768 + 14 + 2);
    assert_ne!(tree.commitment().start, tree.commitment().end);
}

#[path = "internal/release.rs"]
mod release;
#[path = "internal/wire_cases.rs"]
mod wire_cases;
