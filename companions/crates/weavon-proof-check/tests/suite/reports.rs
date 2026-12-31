//! The example reports of RFC 11, RFC 12 and RFC 14 replay to their certificates.

use crate::fixtures::{disarm_report, figure_report, fuel, json::Json, living_report};
use weavon_base::Fuel;
use weavon_proof_check::{Error, Profile, disarm, envelope};

fn examples(file: &str) -> impl Iterator<Item = (&str, Json)> {
    file.lines().map(|line| (line, Json::parse(line)))
}

fn same(sealed: &[u8], expected: &Json) {
    assert_eq!(std::str::from_utf8(sealed).unwrap(), expected.write());
}

#[test]
fn living_examples_replay_to_their_certificate() {
    for (line, report) in examples(include_str!("../data/living.jsonl")) {
        let sealed = envelope(
            Profile::AllDependentsAccounted,
            line.as_bytes(),
            &mut fuel(),
        );
        same(&sealed.unwrap(), &report["certificate"]);
    }
}

#[test]
fn figure_examples_replay_to_their_certificate() {
    for (line, report) in examples(include_str!("../data/recovered.jsonl")) {
        let sealed = envelope(Profile::FigureCover, line.as_bytes(), &mut fuel());
        if (report["task"].text(), report["decision"].text()) == ("refigure", "recovered") {
            same(&sealed.unwrap(), &report["certificate"]);
        } else {
            assert_eq!(sealed.unwrap_err(), Error::Evidence);
        }
    }
}

#[test]
fn disarm_examples_replay_to_their_certificates() {
    for (line, mut report) in examples(include_str!("../data/disarm.jsonl")) {
        let sealed = disarm::certificates(line.as_bytes(), &mut fuel()).unwrap();
        let expected = report["certificates"].list();
        assert_eq!(sealed.len(), expected.len());
        for (sealed, expected) in sealed.iter().zip(expected) {
            same(sealed, expected);
        }
    }
}

#[test]
fn a_false_sign_test_has_no_certificate() {
    let line = include_str!("../data/living.jsonl").lines().nth(1).unwrap();
    let edit = |side: &str, key: &str, value: Json| {
        let mut report = Json::parse(line);
        let nodes = report["nodes"].list();
        let trend = nodes
            .iter_mut()
            .find(|x| x["id"].text() == "trend")
            .unwrap();
        assert_ne!(trend[side][key], value);
        trend[side][key] = value;
        let profile = Profile::AllDependentsAccounted;
        envelope(profile, report.write().as_bytes(), &mut fuel()).map(|_| ())
    };
    let p = |num: &str, den: &str| Json::parse(&format!(r#"{{"num":"{num}","den":"{den}"}}"#));
    for (side, key, value) in [
        ("before", "p", p("1", "64")),
        ("before", "p", p("2", "64")),
        ("before", "p", p("1", "20")),
        ("after", "p", p("1", "32")),
        ("before", "direction", "down".into()),
        ("after", "direction", "up".into()),
        ("before", "ci_low", "2".into()),
        ("before", "ci_high", "5".into()),
        ("after", "ci_high", "-1".into()),
        ("before", "significant", Json::Raw("false".into())),
        ("after", "significant", Json::Raw("true".into())),
    ] {
        assert_eq!(edit(side, key, value), Err(Error::Mismatch), "{side} {key}");
    }
}

/// A replay that stops inside a nested value leaves the depth of its caller.
#[test]
fn a_stopped_report_restores_the_depth_of_its_caller() {
    let seal = |profile: Option<Profile>, body: &[u8], f: &mut Fuel| match profile {
        Some(profile) => envelope(profile, body, f).map(|_| ()),
        None => disarm::certificates(body, f).map(|_| ()),
    };
    let reports = [
        (Some(Profile::FigureCover), figure_report(2).0),
        (Some(Profile::AllDependentsAccounted), living_report(0).0),
        (None, disarm_report(0).0),
    ];
    for (profile, report) in reports {
        let body = report.write();
        let run = |bytes, steps| {
            let mut f = Fuel::new(bytes, steps, 32);
            f.enter().unwrap();
            f.enter().unwrap();
            let answer = seal(profile, body.as_bytes(), &mut f);
            assert_eq!(f.depth(), 2, "{profile:?} {bytes} {steps} {answer:?}");
            (answer, bytes - f.bytes_left(), steps - f.steps_left())
        };
        let (answer, bytes, steps) = run(1 << 26, 1 << 26);
        assert_eq!(answer, Ok(()));
        for part in 0..400 {
            let stopped = run(bytes, steps * part / 400).0;
            assert!(matches!(stopped, Err(Error::Budget(_))), "{stopped:?}");
            // Storage grows into the bytes that are left, so a few less can be enough.
            let stopped = run(bytes * part / 400, steps).0;
            assert!(matches!(stopped, Ok(()) | Err(Error::Budget(_))));
        }
    }
}
