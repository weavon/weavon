//! The question that a host answers, and that no other question has the same digest.

use crate::fixtures::{
    Fixture, Host, all, disarm_question, disarm_report, fuel, hex, json::Json, question,
};
use weavon_base::Fuel;
use weavon_proof_check::{
    Error,
    coverage::{credit, request},
    disarm, wire,
};

fn manifest(certificate: &str) -> Result<String, Error> {
    let bytes = request(certificate.as_bytes(), &mut fuel())?;
    Ok(String::from_utf8(bytes.to_vec()).unwrap())
}

#[test]
fn each_question_has_the_documented_manifest() {
    let mut asked = vec![];
    for Fixture {
        name, certificate, ..
    } in all()
    {
        let operation = match name {
            "layout_optimum" => "join",
            "layout_too_full" => "height_bound",
            "figure_cover" | "all_dependents_accounted" => "report",
            "glyph_mapping_evidence" => "glyph",
            "no_norm_clash" | "merge_conserves_edits" | "tex_dual_output_aligned" => "ledger",
            // These ask nothing here, or no replay supports them.
            _ => {
                assert_eq!(manifest(&certificate), Err(Error::Evidence), "{name}");
                continue;
            }
        };
        let expected = question(&Json::parse(&certificate), operation).write();
        assert_eq!(manifest(&certificate), Ok(expected), "{name}");
        asked.push(name);
    }
    assert_eq!(asked.len(), 8);
}

#[test]
fn the_readme_shows_the_question_of_a_merge() {
    let readme = include_str!("../../README.md");
    let shown = readme.split("```json\n").nth(2).unwrap();
    let (shown, _) = shown.split_once("```").unwrap();
    let merge = all()
        .into_iter()
        .find(|x| x.name == "merge_conserves_edits");
    let asked = manifest(&merge.unwrap().certificate);
    assert_eq!(asked, Ok(Json::parse(shown).write()));
}

#[test]
fn a_disarm_report_has_one_question_for_each_decision() {
    for line in 0..5 {
        let (report, mut host) = disarm_report(line);
        let text = report.write();
        let asked = disarm::request(text.as_bytes(), &mut fuel()).unwrap();
        let expected = disarm_question(&report);
        assert_eq!(std::str::from_utf8(&asked), Ok(&*expected.write()));
        // The last two examples refuse the input before they have a candidate.
        assert_eq!(expected.write().contains("candidate"), line < 3);
        let mut report = report;
        let sealed = disarm::certificates(text.as_bytes(), &mut fuel()).unwrap();
        let sealed = sealed.iter().map(|x| std::str::from_utf8(x).unwrap());
        report["certificates"] = Json::List(sealed.map(Json::parse).collect());
        let verify = |host: &mut Host| disarm::verify(report.write().as_bytes(), host, &mut fuel());
        assert_eq!(verify(&mut host), Ok(()), "{line}");
        assert_eq!(verify(&mut Host::default()), Err(Error::Evidence));
    }
}

/// Every file is present, so only the question can refuse the change.
#[test]
fn an_answer_serves_no_other_question() {
    let mut refused = 0;
    for claim in [
        "merge_conserves_edits",
        "no_norm_clash",
        "tex_dual_output_aligned",
    ] {
        let x = all().into_iter().find(|x| x.name == claim).unwrap();
        let honest = Json::parse(&x.certificate);
        let entries = honest["evidence"]["entries"].write();
        let ids: Vec<_> = honest["evidence"]["entries"]
            .clone()
            .list()
            .iter()
            .map(|x| x["item_id"].write())
            .collect();
        let mut host = Host::default();
        let files = [
            "source",
            "result",
            "other",
            "\"replay.ledger_v1\"",
            "\"replay.ledger_v2\"",
        ];
        for file in files.map(str::to_owned).into_iter().chain([
            format!("[{}]", ids.join(",")),
            format!("[ {}]", ids.join(",")),
        ]) {
            host.add(file.as_bytes());
        }
        host.answer(&question(&honest, "ledger"), &entries);
        let mut run = |change: &dyn Fn(&mut Json)| {
            let mut x = honest.clone();
            change(&mut x);
            let bytes = x.write();
            let alone = wire::replay_certificate(bytes.as_bytes(), &mut fuel());
            assert_eq!(alone, Ok(wire::CheckerResult::Verified), "{bytes}");
            credit(bytes.as_bytes(), &mut host, &mut fuel()).map(|_| ())
        };
        assert_eq!(run(&|_| {}), Ok(()));
        let digest = |x: &mut Json, file: &str| *x = hex(file.as_bytes()).as_str().into();
        let spaced = format!("[ {}]", ids.join(","));
        let changes: [&dyn Fn(&mut Json); 12] = [
            &|x| {
                digest(&mut x["output"]["digest_sha256"], "other");
                x["output"]["byte_size"] = 5.into();
            },
            &|x| x["output"]["artifact_id"] = "other.bin".into(),
            &|x| x["output"]["role"] = "other".into(),
            &|x| {
                digest(&mut x["inputs"][0]["digest_sha256"], "other");
                x["inputs"][0]["byte_size"] = 5.into();
            },
            &|x| {
                let first = x["inputs"][0].clone();
                x["inputs"].list().push(first);
                x["inputs"][1]["role"] = "second".into();
            },
            &|x| {
                x["policy"]["policy_id"] = "replay.ledger_v2".into();
                let policy = &mut x["policy"]["policy_digest_sha256"];
                digest(policy, "\"replay.ledger_v2\"");
            },
            &|x| x["policy"]["policy_version"] = "1.0.1".into(),
            &|x| x["revision"]["revision_id"] = "rev-8".into(),
            &|x| x["revision"]["generation"] = 8.into(),
            &|x| digest(&mut x["revision"]["source_tree_digest_sha256"], "other"),
            &|x| x["coverage"]["population_source"] = "other.inventory".into(),
            &|x| digest(&mut x["coverage"]["population_digest"], &spaced),
        ];
        for (at, change) in changes.iter().enumerate() {
            assert_eq!(run(change), Err(Error::Evidence), "{claim} {at}");
            refused += 1;
        }
    }
    assert_eq!(refused, 36);
}

#[test]
fn a_question_costs_its_budget() {
    let x = all().into_iter().find(|x| x.name == "layout_optimum");
    let x = x.unwrap().certificate;
    let run = |bytes, steps| request(x.as_bytes(), &mut Fuel::new(bytes, steps, 64)).map(|_| ());
    assert_eq!(run(1 << 20, 1 << 20), Ok(()));
    assert!(matches!(run(100, 1 << 20), Err(Error::Budget(_))));
    assert!(matches!(run(1 << 20, 100), Err(Error::Budget(_))));
}
