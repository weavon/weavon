//! Write valid certificates, RFC 10 graphs and negative controls to a directory.
//!
//! `valid` holds RFC 7 v1.0 certificates. Each file in `shape` breaks the schema.
//! Each file in `proof` has a valid shape and a false proof. `altered.jsonl` holds
//! altered certificates and graphs with the answer of this crate. `large` holds the
//! proofs that the benchmark replays.

#[path = "../tests/fixtures/mod.rs"]
mod fixtures;

use fixtures::{
    Fixture, Host, VERDICTS,
    edits::{broken_shapes, changed_values},
    fuel,
    json::Json,
    norm, standalone, v,
};
use std::{collections::BTreeSet, fs, path::Path};
use weavon_proof_check::{Branch, Dual, Fraction, Proof, Var, emit};

fn edited(x: &Fixture, edit: impl Fn(&mut Json)) -> String {
    let mut tree = Json::parse(&x.certificate);
    edit(&mut tree);
    tree.write()
}

fn shape_controls(all: &[Fixture]) -> Vec<(String, String)> {
    let mut out = vec![];
    for (at, key) in VERDICTS.iter().enumerate() {
        for part in ["", "coverage", "evidence", "output"] {
            let x = &all[at % all.len()];
            let text = edited(x, |tree| {
                let node = if part.is_empty() {
                    tree
                } else {
                    &mut tree[part]
                };
                node[*key] = Json::Raw("true".into());
            });
            out.push((format!("{key}_in_{part}_of_{}", x.name), text));
        }
    }
    let first = &all[0];
    let mut push = |name: &str, edit: &dyn Fn(&mut Json)| {
        out.push((name.into(), edited(first, edit)));
    };
    push("trailing_newline_in_id", &|x| {
        x["certificate_id"] = "cert_0011223344556677\n".into()
    });
    push("unknown_claim", &|x| x["claim"] = "all_good".into());
    push("missing_policy", &|x| drop(x.map().remove("policy")));
    push("fractional_count", &|x| {
        x["coverage"]["covered"] = Json::Raw("2.5".into())
    });
    push("negative_count", &|x| {
        x["output"]["byte_size"] = Json::from(-1)
    });
    push("uppercase_digest", &|x| {
        x["output"]["digest_sha256"] = "A".repeat(64).as_str().into()
    });
    push("signed_zero", &|x| {
        x["evidence"]["derived_rhs"]["num"] = "-0".into()
    });
    push("zero_denominator", &|x| {
        x["evidence"]["derived_rhs"]["den"] = "0".into()
    });
    push("core_of_one", &|x| {
        x["evidence"]["core_ids"].list().truncate(1)
    });
    out
}

fn proof_controls(all: &[Fixture]) -> Vec<(String, String)> {
    let find = |name: &str| all.iter().find(|x| x.name == name).unwrap();
    let edit = |name: &str, label: &str, edit: &dyn Fn(&mut Json)| {
        (format!("{name}_{label}"), edited(find(name), edit))
    };
    vec![
        edit("norm_clash_farkas", "wrong_multiplier", &|x| {
            x["evidence"]["multipliers"][0]["num"] = "2".into();
        }),
        edit("norm_clash_farkas", "unreduced_fraction", &|x| {
            let multiplier = &mut x["evidence"]["multipliers"][0];
            multiplier["num"] = "2".into();
            multiplier["den"] = "2".into();
        }),
        edit("norm_clash_split", "moved_bound", &|x| {
            x["evidence"]["split_bound"] = "1".into();
        }),
        edit("layout_optimum", "cheaper_candidate", &|x| {
            let candidate = &mut x["evidence"]["candidates"][1];
            candidate["suffix_cost"]["num"] = "1".into();
            candidate["total_cost"]["num"] = "1".into();
        }),
        edit("layout_too_full", "budget_that_fits", &|x| {
            x["evidence"]["available_budget"]["num"] = "2966080".into();
        }),
        edit("figure_cover", "hidden_residual", &|x| {
            x["evidence"]["entries"][0]["disposition"] = "residual".into();
        }),
        edit("safe_output", "other_result", &|x| {
            x["output"]["digest_sha256"] = "0".repeat(64).as_str().into();
        }),
        edit("merge_conserves_edits", "more_covered_than_total", &|x| {
            x["coverage"]["covered"] = Json::from(4);
        }),
    ]
}

/// A dense combination of `width + 1` rows that has full rank.
fn dense(sample: &Fixture, width: usize) -> String {
    let mut seed = 1u32;
    let mut digit = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        i64::from(seed >> 16) % 19 - 9
    };
    let number = |n: i64| Json::parse(&format!(r#"{{"num":"{n}","den":"1"}}"#));
    let mut rows: Vec<Vec<i64>> = (0..width)
        .map(|_| (0..width).map(|_| digit()).collect())
        .collect();
    let weights: Vec<_> = (0..width as i64).map(|n| n % 7 + 1).collect();
    let column = |at: usize| {
        -rows
            .iter()
            .zip(&weights)
            .map(|(row, w)| row[at] * w)
            .sum::<i64>()
    };
    rows.push((0..width).map(column).collect());
    edited(sample, |x| {
        let names = |prefix: &str, len: usize| {
            Json::List(
                (0..len)
                    .map(|n| format!("{prefix}{n:03}").as_str().into())
                    .collect(),
            )
        };
        let evidence = &mut x["evidence"];
        evidence["variables"] = names("x_", width);
        evidence["core_ids"] = names("c_", width + 1);
        let row = |(at, row): (usize, &Vec<i64>)| {
            let mut out = Json::Map(Default::default());
            out["id"] = format!("c_{at:03}").as_str().into();
            out["coeffs"] = Json::List(row.iter().map(|&n| number(n)).collect());
            out["rhs"] = number(if at == width { -1 } else { 0 });
            out["strict"] = Json::Raw("false".into());
            out
        };
        evidence["constraints"] = Json::List(rows.iter().enumerate().map(row).collect());
        let all = weights.iter().chain([&1]);
        evidence["multipliers"] = Json::List(all.map(|&n| number(n)).collect());
        evidence["derived_rhs"] = number(-1);
    })
}

/// Refute each integer between `-2^(depth - 1)` and `2^(depth - 1)` in its own leaf.
fn tree(depth: usize) -> String {
    fn grow(path: &mut Vec<(bool, i128)>, low: i128, high: i128, out: &mut Vec<Branch>) -> u32 {
        if low == high {
            // `2n <= 1` refutes `n >= low > 0`, and `2n >= 1` refutes `n <= low <= 0`.
            let positive = low > 0;
            let at = path.iter().position(|&x| x == (positive, low)).unwrap();
            let weight = |on: bool, n| Fraction::integer(if on { n } else { 0 });
            let mut multipliers = vec![weight(positive, 1), weight(!positive, 1)];
            multipliers.extend((0..path.len()).map(|x| weight(x == at, 2)));
            out.push(Branch::Leaf(Dual {
                multipliers: v(multipliers),
                rhs: Fraction::integer(if positive { 1 - 2 * low } else { 2 * low - 1 }),
                strict: false,
            }));
            return out.len() as u32 - 1;
        }
        let bound = (low + high).div_euclid(2);
        path.push((false, bound));
        let left = grow(path, low, bound, out);
        path.pop();
        path.push((true, bound + 1));
        let right = grow(path, bound + 1, high, out);
        path.pop();
        out.push(Branch::Split {
            var: Var(0),
            bound,
            left,
            right,
        });
        out.len() as u32 - 1
    }
    let (case, mut found) = norm::half();
    let mut postorder = vec![];
    let end = 1i128 << (depth - 1);
    grow(&mut vec![], 1 - end, end, &mut postorder);
    found.proof = Proof::Split {
        postorder: v(postorder),
    };
    let instance = case.decode(&mut Host::default(), &mut fuel()).unwrap();
    let bundle = emit(&instance, &found, &mut fuel()).unwrap();
    String::from_utf8(bundle.certificate.unwrap().into_vec()).unwrap()
}

/// Alter each certificate and each graph, and record the answer of this crate.
fn altered(all: &[Fixture]) -> String {
    let mut lines = String::new();
    let mut seen = BTreeSet::new();
    let mut push = |kind: &str, (label, at, text): (&str, String, String), accepted: bool| {
        if seen.insert(text.clone()) {
            let row = [
                ("accepted", Json::Raw(accepted.to_string())),
                ("edit", format!("{label} at {at}").as_str().into()),
                ("kind", kind.into()),
                ("text", Json::Text(text)),
            ];
            let row = Json::Map(row.map(|(key, x)| (key.into(), x)).into());
            lines += &(row.write() + "\n");
        }
    };
    for x in all {
        let edits = broken_shapes(&x.certificate).into_iter();
        for edit in edits.chain(changed_values(&x.certificate)) {
            let accepted = standalone(&edit.2, &mut fuel()).is_ok();
            push("certificate", edit, accepted);
        }
    }
    let mut cases = vec![norm::escrow().0, norm::half().0, norm::unlocked().0];
    let exception = norm::overriding("except_as_provided", "cl_2_grant", "cl_1_ban");
    cases[2].graph["overrides"] = exception;
    cases.extend(norm::examples());
    for case in cases {
        for edit in changed_values(&case.graph.write()) {
            let mut copy = case.clone();
            copy.graph = Json::parse(&edit.2);
            // The manifest follows the edit, so only the graph decides the answer.
            if let Some(documents) = copy.graph.map().get("documents") {
                copy.manifest = documents.write();
            }
            let accepted = copy.decode(&mut Host::default(), &mut fuel()).is_ok();
            push("norm_graph", edit, accepted);
        }
    }
    lines
}

fn write(root: &Path, folder: &str, files: Vec<(String, String)>) -> std::io::Result<()> {
    let folder = root.join(folder);
    fs::create_dir_all(&folder)?;
    println!("{} {}", files.len(), folder.file_name().unwrap().display());
    for (name, text) in files {
        fs::write(folder.join(name + ".json"), text)?;
    }
    Ok(())
}

fn main() -> std::io::Result<()> {
    let root = std::env::args_os()
        .nth(1)
        .expect("usage: emit_rfc7_fixtures DIRECTORY");
    let root = Path::new(&root);
    let mut all = fixtures::all();
    for x in &all {
        assert_eq!((x.check)(&x.certificate, &mut fuel()), Ok(()), "{}", x.name);
    }
    let glyph = all.pop().unwrap();
    let mut shape = shape_controls(&all);
    let proof = proof_controls(&all);
    for (name, text) in shape.iter().chain(&proof) {
        assert!(standalone(text, &mut fuel()).is_err(), "{name}");
    }
    // RFC 7 v1.1 is additive, so the locked v1.0 checkers must refuse its claim.
    shape.push((glyph.name.into(), glyph.certificate));
    let grounded = all.iter().filter(|x| x.grounded).count();
    println!(
        "{grounded} of {} valid certificates also replay their files",
        all.len()
    );
    let large = vec![
        ("farkas_dense_64".into(), dense(&all[2], 64)),
        ("split_4096_leaves".into(), tree(12)),
    ];
    for (name, text) in &large {
        assert_eq!(standalone(text, &mut fuel()), Ok(()), "{name}");
    }
    write(root, "large", large)?;
    fs::write(root.join("contract.txt"), norm::CONTRACT)?;
    let altered = altered(&all);
    println!("{} altered.jsonl", altered.lines().count());
    write(
        root,
        "valid",
        all.into_iter()
            .map(|x| (x.name.into(), x.certificate))
            .collect(),
    )?;
    let graphs = fixtures::graphs().into_iter();
    write(root, "graph", graphs.map(|x| (x.0.into(), x.1)).collect())?;
    write(root, "shape", shape)?;
    write(root, "proof", proof)?;
    fs::write(root.join("altered.jsonl"), altered)
}
