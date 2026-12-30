#[path = "../tests/common/mod.rs"]
mod common;
use common::*;
use std::{fs, path::PathBuf};
use weavon_smt::Answer;
fn main() {
    let dir = PathBuf::from(std::env::args_os().nth(1).expect("output directory"));
    fs::create_dir_all(&dir).unwrap();
    let mut snapshots = String::new();
    for &name in VALID {
        let mut room = room(name);
        let mut f = fuel();
        let a = room.run(&mut f);
        snapshots.push_str(&snapshot(name, &a));
        snapshots.push('\n');
        let graph = std::str::from_utf8(a.graph.as_ref().expect("complete graph")).unwrap();
        fs::write(dir.join(format!("{name}.graph.json")), graph).unwrap();
        fs::write(dir.join(format!("{name}.inventory.json")), room.inventory).unwrap();
        fs::write(dir.join(format!("{name}.norm_graph.json")), room.graph).unwrap();
        fs::write(dir.join(format!("{name}.manifest.json")), room.manifest).unwrap();
        fs::write(dir.join(format!("{name}.policy.json")), room.policy).unwrap();
        for id in room.sources {
            fs::write(dir.join(format!("{name}.{id}.source")), id).unwrap();
        }
        let mut kind = "sat";
        match &a.answers[0] {
            Answer::Clash { bundle, .. } => {
                kind = "derivation";
                fs::write(
                    dir.join(format!("{name}.deletion_inputs.json")),
                    &*bundle.deletion_inputs,
                )
                .unwrap();
                if let Some(cert) = &bundle.certificate {
                    kind = "arithmetic";
                    fs::write(dir.join(format!("{name}.cert.json")), &**cert).unwrap();
                    if name == "integer" {
                        let bytes = std::str::from_utf8(cert).unwrap();
                        for (n, x, y) in [
                            ("den", r#""den":"1""#, r#""den":"0""#),
                            ("branch", "farkas_leaf", "leaf"),
                        ] {
                            let bad = bytes.replacen(x, y, 1);
                            assert_ne!(bytes, bad);
                            fs::write(dir.join(format!("bad-{n}.cert.json")), bad).unwrap();
                        }
                    }
                }
            }
            Answer::Unreachable { .. } => kind = "unreachable",
            Answer::Sat { .. } => {}
            Answer::Unknown { cause, .. } => panic!("{cause:?}"),
        }
        if name == "escrow" {
            for (n, x, y) in [
                ("zero", r#""num":"0""#, r#""num":"-0""#),
                (
                    "guard",
                    r#""guard_satisfied":true"#,
                    r#""guard_satisfied":false"#,
                ),
                (
                    "minimal",
                    r#""minimal_deletion_checked":true"#,
                    r#""minimal_deletion_checked":false"#,
                ),
                (
                    "verdict",
                    r#""schema_version":"1.0""#,
                    r#""schema_version":"1.0","verdict":true"#,
                ),
            ] {
                let bad = graph.replacen(x, y, 1);
                assert_ne!(bad, graph);
                fs::write(dir.join(format!("bad-{n}.graph.json")), bad).unwrap();
            }
        }
        println!("{name} {kind}");
    }
    fs::write(dir.join("fixtures.jsonl"), snapshots).unwrap();
}
