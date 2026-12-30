//! Altered certificates, and the proof that every one is refused.

use crate::fixtures::{
    Fixture, Host, add_outlines, all, disarm_report,
    edits::{broken_shapes, changed_values},
    figure_report, fuel, glyph_certificate, glyph_evidence, glyph_files,
    json::Json,
    living_report, norm, standalone, v,
};
use std::collections::{BTreeMap, BTreeSet};
use weavon_base::Fuel;
use weavon_proof_check::{
    Error, Profile, R,
    coverage::credit,
    disarm, envelope,
    glyph::{self, Files},
    norm::{Bundle, emit, replay},
    verify,
};

/// Count refused altered texts by label and print the ones that were accepted.
#[derive(Default)]
struct Tally {
    refused: BTreeMap<String, usize>,
    texts: BTreeSet<String>,
    accepted: Vec<String>,
}

impl Tally {
    fn add(&mut self, group: &str, (label, at, text): (&str, String, String), answer: R<()>) {
        match answer {
            Ok(()) => self.accepted.push(format!("{group}: {label} at {at}")),
            Err(Error::Budget(e)) => panic!("{group}: {label} at {at}: {e:?}"),
            Err(_) if self.texts.insert(text) => {
                *self.refused.entry(format!("{group}: {label}")).or_default() += 1;
            }
            Err(_) => {}
        }
    }
    fn finish(self, name: &str) {
        for (label, count) in &self.refused {
            println!("{count:6} {label}");
        }
        println!(
            "{:6} distinct {name} refused, {} accepted",
            self.texts.len(),
            self.accepted.len()
        );
        assert_eq!(self.accepted, Vec::<String>::new());
    }
}

#[test]
fn no_broken_shape_is_accepted() {
    let mut tally = Tally::default();
    for x in all() {
        for edit in broken_shapes(&x.certificate) {
            let answer = standalone(&edit.2, &mut fuel());
            tally.add(x.name, edit, answer);
        }
    }
    assert!(tally.texts.len() >= 1000);
    tally.finish("certificates with a broken shape");
}

/// Fields that name a producer. RFC 7 binds no claim to them, and no request has them.
const LABELS: [&str; 3] = ["certificate_id", "checker_version", "producer"];

fn grounded() -> Vec<Fixture> {
    all().into_iter().filter(|x| x.grounded).collect()
}

#[test]
fn no_changed_value_is_accepted_with_the_files() {
    let mut tally = Tally::default();
    for x in grounded() {
        // These certificates have one spelling, so their labels are bound as well.
        let mut renamed = Json::parse(&x.certificate);
        renamed["producer"] = "other 1.0".into();
        let exact = (x.check)(&renamed.write(), &mut fuel()).is_err();
        for edit in changed_values(&x.certificate) {
            let (label, at, text) = &edit;
            let free = LABELS.contains(&&**at);
            // A set of pins has no order in RFC 7.
            let order = *label == "element moved" && at == "evidence.bound_digests";
            // A complete ledger that is marked as partial makes a smaller claim, and it is true.
            let partial = at == "evidence.inline_complete" && text.contains("_complete\":false");
            if !exact && (free || order || partial) {
                continue;
            }
            let answer = (x.check)(text, &mut fuel());
            tally.add(x.name, edit, answer);
        }
    }
    assert!(tally.texts.len() >= 1000);
    tally.finish("certificates with a changed value");
}

#[test]
fn a_standalone_witness_allows_no_other_number() {
    let mut tally = Tally::default();
    for x in all().into_iter().filter(|x| !x.grounded) {
        for edit in changed_values(&x.certificate) {
            let (label, at, text) = &edit;
            let digest = *label == "digest" && at == "evidence.bound_digests.digest_sha256";
            let count = *label == "count" && at.starts_with("evidence.") && at.ends_with("items");
            if *label == "exact number" || digest || count {
                let answer = standalone(text, &mut fuel());
                tally.add(x.name, edit, answer);
            }
        }
        // No replay of these claims reads their files, so they get no credit.
        let refused = credit(x.certificate.as_bytes(), &mut Host::default(), &mut fuel());
        assert_eq!(refused, Err(Error::Evidence), "{}", x.name);
    }
    tally.finish("standalone witnesses");
}

/// Seal a changed report again and show it to a host that reads the true sources.
///
/// The host gives the true answer to every request, so the request binding cannot
/// hide a missing comparison.
fn forge(
    tally: &mut Tally,
    group: &str,
    (report, mut host): (Json, Host),
    seal: impl Fn(&mut Json, &mut Fuel) -> R<()>,
    verify: impl Fn(&str, &mut Host, &mut Fuel) -> R<()>,
) {
    let mut body = report;
    body.map().retain(|key, _| !key.starts_with("certificate"));
    let mut honest = body.clone();
    seal(&mut honest, &mut fuel()).unwrap();
    verify(&honest.write(), &mut host, &mut fuel()).unwrap();
    host.lenient = true;
    let mut sealed = 0;
    for edit in changed_values(&body.write()) {
        let mut report = Json::parse(&edit.2);
        let answer = seal(&mut report, &mut fuel()).and_then(|()| {
            sealed += 1;
            verify(&report.write(), &mut host, &mut fuel())
        });
        tally.add(group, edit, answer);
    }
    println!("{sealed:6} changed copies of one {group} report have a consistent certificate");
}

fn text(bytes: &[u8]) -> Json {
    Json::parse(std::str::from_utf8(bytes).unwrap())
}

#[test]
fn no_forged_report_is_accepted() {
    let mut tally = Tally::default();
    let figures = [2, 3, 4].map(|line| (Profile::FigureCover, "figure", figure_report(line)));
    let living = [0, 1, 2, 3, 4, 5, 6, 7].map(living_report);
    let living = living.map(|x| (Profile::AllDependentsAccounted, "living", x));
    for (profile, name, case) in figures.into_iter().chain(living) {
        let seal = |x: &mut Json, f: &mut Fuel| {
            x["certificate"] = text(&envelope(profile, x.write().as_bytes(), f)?);
            Ok(())
        };
        let verify =
            |x: &str, host: &mut Host, f: &mut Fuel| verify(profile, x.as_bytes(), host, f);
        forge(&mut tally, name, case, seal, verify);
    }
    let seal = |x: &mut Json, f: &mut Fuel| {
        let all = disarm::certificates(x.write().as_bytes(), f)?;
        x["certificates"] = Json::List(all.iter().map(|x| text(x)).collect());
        Ok(())
    };
    let verify = |x: &str, host: &mut Host, f: &mut Fuel| disarm::verify(x.as_bytes(), host, f);
    for case in [0, 1, 2].map(disarm_report) {
        forge(&mut tally, "disarm", case, seal, verify);
    }
    assert!(tally.texts.len() >= 1000);
    tally.finish("forged reports");
}

#[test]
fn no_forged_glyph_evidence_is_accepted() {
    let mut tally = Tally::default();
    let files = glyph_files();
    let mut counted = 0;
    for edit in changed_values(&glyph_evidence().write()) {
        let files = Files {
            inventory: files[1].1.as_bytes(),
            references: files[2].1.as_bytes(),
            normalization: files[3].1.as_bytes(),
        };
        let answer = glyph::tally(edit.2.as_bytes(), files, &mut fuel());
        let answer = answer.and_then(|counts| {
            counted += 1;
            let (certificate, mut host) = glyph_certificate(&edit.2, counts);
            add_outlines(&mut host);
            host.lenient = true;
            credit(certificate.as_bytes(), &mut host, &mut fuel()).map(|_| ())
        });
        tally.add("glyph", edit, answer);
    }
    println!("{counted:6} changed evidence files have consistent counts");
    tally.finish("forged glyph evidence files");
}

#[test]
fn no_forged_finding_is_accepted() {
    let mut tally = Tally::default();
    let cases = [
        ("farkas", norm::escrow()),
        ("split", norm::half()),
        ("derived", norm::unlocked()),
    ];
    for (name, (case, clash)) in cases {
        let mut host = Host::default();
        let instance = case.decode(&mut host, &mut fuel()).unwrap();
        let honest = emit(&instance, &clash, &mut fuel()).unwrap();
        assert_eq!(replay(&instance, &honest, &mut host, &mut fuel()), Ok(()));
        let finding = text(&honest.finding).write();
        let deletions = text(&honest.deletion_inputs).write();
        let certificate = honest.certificate.as_ref().map(|x| text(x).write());
        let mut check = |finding: &str, deletions: &str| {
            let bytes = |s: &str| v(s.bytes());
            let bundle = Bundle {
                finding: bytes(finding),
                certificate: certificate.as_deref().map(bytes),
                deletion_inputs: bytes(deletions),
            };
            replay(&instance, &bundle, &mut host, &mut fuel())
        };
        for edit in changed_values(&finding) {
            // The premises of an inference are a set, so their order changes no proof.
            if edit.0 == "element moved" && edit.1.ends_with("premises") {
                continue;
            }
            let answer = check(&edit.2, &deletions);
            tally.add(&format!("{name} finding"), edit, answer);
        }
        for edit in changed_values(&deletions) {
            let answer = check(&finding, &edit.2);
            tally.add(&format!("{name} deletions"), edit, answer);
        }
    }
    tally.finish("forged findings and deletion inputs");
}
