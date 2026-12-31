mod support;
use std::{env, fs, path::PathBuf};
use support::*;
use weavon_norm::Answer;

fn main() {
    let out = PathBuf::from(env::args_os().nth(1).expect("output directory"));
    fs::create_dir_all(&out).unwrap();
    for (name, r) in suite() {
        let report = run(&r, &mut fuel());
        let graph = report.analysis.graph.as_deref().expect("complete analysis");
        fs::write(out.join(format!("{name}.json")), graph).unwrap();
        let pins = out.join(format!("{name}.replay"));
        fs::create_dir_all(&pins).unwrap();
        let e = &report.evidence;
        for (role, bytes) in [
            ("norm_graph", &e.graph),
            ("inventory", &e.inventory),
            ("manifest", &e.manifest),
            ("policy", &e.policy),
        ] {
            fs::write(pins.join(role), bytes).unwrap();
        }
        for source in &report.inventory.sources {
            fs::write(pins.join(&source.id), &source.text).unwrap();
        }
        fs::write(pins.join("consolidated"), report.inventory.document.text()).unwrap();
        for (i, edit) in report.inventory.edits.iter().enumerate() {
            fs::write(pins.join(format!("edit_{i}")), edit.to_json()).unwrap();
        }
        for (i, answer) in report.analysis.answers.iter().enumerate() {
            let kind = match answer {
                Answer::Clash { bundle, .. } => {
                    fs::write(pins.join(format!("finding_{i}")), &*bundle.finding).unwrap();
                    fs::write(
                        pins.join(format!("deletion_inputs_{i}")),
                        &*bundle.deletion_inputs,
                    )
                    .unwrap();
                    if let Some(cert) = &bundle.certificate {
                        fs::write(out.join(format!("{name}_{i}_certificate.json")), &**cert)
                            .unwrap();
                    }
                    "clash"
                }
                Answer::Sat { .. } => "sat",
                Answer::Unreachable { .. } => "unreachable",
                Answer::Unknown { .. } => panic!("incomplete context"),
            };
            println!("{name} {kind} {:?}", report.inventory.coverage);
        }
    }
}
