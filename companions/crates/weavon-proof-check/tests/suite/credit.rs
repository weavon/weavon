//! What a credited certificate counts, and what a replay costs.

use crate::fixtures::{
    Fixture, Host, add_outlines, all, fuel, glyph_certificate, glyph_evidence, glyph_files,
    json::Json,
};
use weavon_base::Fuel;
use weavon_proof_check::{
    Error, Fraction, R,
    coverage::{credit, share},
    glyph::{Files, tally},
    wire::{CheckerResult, Coverage, CoverageUnit},
};

#[test]
fn a_short_budget_never_refuses_a_proof() {
    for x in all() {
        let mut full = fuel();
        assert_eq!((x.check)(&x.certificate, &mut full), Ok(()));
        let bytes = fuel().bytes_left() - full.bytes_left();
        let steps = fuel().steps_left() - full.steps_left();
        let run = |bytes, steps| {
            let mut f = Fuel::new(bytes, steps, 64);
            let answer = (x.check)(&x.certificate, &mut f);
            assert_eq!(f.depth(), 0, "{}", x.name);
            answer
        };
        assert_eq!(run(bytes, steps), Ok(()), "{}", x.name);
        for part in 0..8 {
            for answer in [run(bytes * part / 8, steps), run(bytes, steps * part / 8)] {
                assert!(
                    matches!(answer, Err(Error::Budget(_))),
                    "{} {part} {answer:?}",
                    x.name
                );
            }
        }
        assert!(
            matches!(run(bytes, steps - 1), Err(Error::Budget(_))),
            "{}",
            x.name
        );
        // Storage grows into the bytes that are left, so one byte less can be enough.
        assert!(
            matches!(run(bytes - 1, steps), Ok(()) | Err(Error::Budget(_))),
            "{}",
            x.name
        );
    }
}

fn named(name: &str) -> Fixture {
    all().into_iter().find(|x| x.name == name).unwrap()
}

#[test]
fn a_partial_ledger_shows_true_entries_only() {
    let x = named("no_norm_clash");
    let check = |change: fn(&mut Json)| {
        let mut certificate = Json::parse(&x.certificate);
        certificate["evidence"]["inline_complete"] = Json::Raw("false".into());
        change(&mut certificate["evidence"]["entries"]);
        (x.check)(&certificate.write(), &mut fuel())
    };
    assert_eq!(check(|_| {}), Ok(()));
    assert_eq!(check(|x| drop(x.list().remove(0))), Ok(()));
    assert_eq!(check(|x| x.list().clear()), Ok(()));
    assert_eq!(
        check(|x| x[0]["owner_or_reason"] = "other".into()),
        Err(Error::Mismatch)
    );
    assert_eq!(check(|x| x.list().rotate_left(1)), Err(Error::Mismatch));
}

#[test]
fn a_share_is_exact() {
    let covered = |covered, total| {
        let population = weavon_base::hash::Sha256::digest(b"[]");
        let coverage = Coverage {
            unit: CoverageUnit::Atom,
            covered,
            total,
            population,
            population_source: "independent.fixture",
            inapplicable: None,
        };
        share(&coverage, &mut fuel())
    };
    assert_eq!(covered(2, 6), Ok(Some(Fraction { num: 1, den: 3 })));
    assert_eq!(covered(u64::MAX, u64::MAX), Ok(Some(Fraction::integer(1))));
    assert_eq!(covered(0, 0), Ok(None));
    assert_eq!(covered(7, 6), Err(Error::Inventory));
}

/// Score the drawing of the first glyph, which claims to be an `A`.
///
/// Each family lists its distances to `A`, `B` and `C`.
fn first_glyph(mono: [u64; 3], serif: [u64; 3]) -> R<u64> {
    let mut evidence = glyph_evidence();
    for (at, distance) in mono.into_iter().chain(serif).enumerate() {
        let parts = vec![Json::from(distance as i64); 4];
        evidence["glyphs"][0]["distances"][at] = Json::List(parts);
    }
    let files = glyph_files();
    let files = Files {
        inventory: files[1].1.as_bytes(),
        references: files[2].1.as_bytes(),
        normalization: files[3].1.as_bytes(),
    };
    // The second glyph is always decisive.
    tally(evidence.write().as_bytes(), files, &mut fuel()).map(|(covered, _)| covered - 1)
}

#[test]
fn a_glyph_counts_only_beyond_each_margin() {
    // Near its own text, and every rival is 200 farther.
    assert_eq!(first_glyph([100, 300, 300], [900, 900, 900]), Ok(1));
    assert_eq!(first_glyph([101, 900, 900], [900, 900, 900]), Ok(0));
    assert_eq!(first_glyph([100, 299, 900], [900, 900, 900]), Ok(0));
    // Far from its own text, and both families are near one rival.
    assert_eq!(first_glyph([400, 100, 200], [400, 200, 900]), Ok(1));
    assert_eq!(first_glyph([399, 100, 200], [400, 200, 900]), Ok(0));
    assert_eq!(first_glyph([400, 101, 900], [400, 200, 900]), Ok(0));
    assert_eq!(first_glyph([400, 100, 199], [400, 200, 900]), Ok(0));
    assert_eq!(first_glyph([400, 100, 200], [400, 201, 900]), Ok(0));
    assert_eq!(
        first_glyph([1001, 100, 200], [400, 200, 900]),
        Err(Error::Range)
    );
}

#[test]
fn credit_repeats_the_replayed_result() {
    let evidence = glyph_evidence().write();
    let (certificate, mut host) = glyph_certificate(&evidence, (2, 3));
    add_outlines(&mut host);
    let result = credit(certificate.as_bytes(), &mut host, &mut fuel());
    assert!(
        !matches!(result, Ok(CheckerResult::Rejected) | Err(_)),
        "{result:?}"
    );
    // The producer cannot raise the count, even with a consistent envelope.
    let (certificate, mut host) = glyph_certificate(&evidence, (3, 3));
    add_outlines(&mut host);
    let result = credit(certificate.as_bytes(), &mut host, &mut fuel());
    assert_eq!(result, Err(Error::Inventory));
    let missing = credit(certificate.as_bytes(), &mut Host::default(), &mut fuel());
    assert_eq!(missing, Err(Error::Evidence));
}
